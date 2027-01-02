//! The variable of a `for` over a range of untyped integers, `for i in 0 .. 4`, R-261: it takes the type of its first use
//! whose place wants an integer type, and that use stands behind the range. For the body of a function or a constant:
//!
//! 1. `range_types_settle` checks the body, and again where a variable became another type than the `s32` that its range
//!    and the rows before the use were checked with, now with the types found.
//! 2. `range_open` finds such a `for` at the `let` of its walk, and `range_variable_bind` the variable of it.
//! 3. `range_variable_open` keeps a read of the variable as an open value, as a literal there would be one.
//! 4. `range_variable_build` makes the row of the read, and the type that its place wants the variable's.

use super::names::Binding;
use super::open_values::OpenGroup;
use super::uses::{Argument, Scratch, is_integer, row_count};
use super::{BodyChecker, BodyRead, CheckedBody, Expression, Place, Seen, Type};
use crate::diagnostic::Applicability;
use crate::interpret::refusal_take;
use crate::lang::Scalar;
use crate::precedence::{FoldRef, Folded};
use crate::syntax::{NodeIndex, NodeKind};

/// The type that the uses of a variable give its range, the operator `range` of `BodyChecker::folded`.
#[derive(Clone, Copy)]
pub(super) struct RangeType {
    range: u32,
    written: Type,
}

/// A variable of such a range: its local, and while it `is_open`, how many types were told when it was first read where
/// nothing wants one, which are those that do not follow from that read. `names_from` is the least count of names while
/// it is in scope.
#[derive(Clone, Copy)]
pub(super) struct RangeVariable {
    range: u32,
    local: u32,
    names_from: u32,
    is_open: bool,
    told_before_read: Option<u32>,
}

/// The range whose `for` is about to bind its variable, and the mark of what that `for` wrote.
#[derive(Clone, Copy)]
struct BoundNext {
    range: u32,
    mark: u32,
    is_open: bool,
}

/// The `for` loops over untyped ranges in the body being checked. The first `known_count` of the types `told` are those
/// that the checks before this one found, by their ranges, and the `variables` stand by their locals. The body
/// `is_outdated` once a variable became another type than the rows before it were checked with. `is_default` says that
/// the type an open value is built as is the one it has where no place wants any.
///
/// A variable that became another type after it was read as an `s32` left locals of that type, `let held := i`. While as
/// many names as `stale_from` are in scope, one of them may be such a local, and no type is told that may follow from
/// it: the next check finds it. A value that leaves a labelled block takes its type out to `left_to`.
pub(super) struct RangeVariables {
    told: Scratch<RangeType>,
    known_count: usize,
    variables: Scratch<RangeVariable>,
    bound_next: Option<BoundNext>,
    stale_from: Option<u32>,
    left_to: Option<u32>,
    is_outdated: bool,
    pub(super) is_default: bool,
}

impl RangeVariables {
    pub(super) const fn new() -> Self {
        Self {
            told: Scratch::unused(),
            known_count: 0,
            variables: Scratch::unused(),
            bound_next: None,
            stale_from: None,
            left_to: None,
            is_outdated: false,
            is_default: false,
        }
    }

    pub(super) fn is_outdated(&self) -> bool {
        self.is_outdated
    }

    /// Notes that only `name_count` names are in scope any more.
    pub(super) fn scope_close(&mut self, name_count: u32) {
        self.stale_from = self.stale_from.filter(|&from| from <= name_count);
        self.left_to = self.left_to.filter(|&from| from <= name_count);
    }

    /// Notes that a value leaves a labelled block, around which `name_count` names are in scope.
    pub(super) fn block_value_leave(&mut self, name_count: u32) {
        self.left_to = Some(self.left_to.map_or(name_count, |from| from.min(name_count)));
        self.stale_from = self.stale_from.map(|from| from.min(name_count));
    }

    /// Notes that a local of a stale type may be in scope while the variable bound at `names_from` is.
    fn stale_note(&mut self, names_from: u32) {
        self.stale_from = [Some(names_from), self.left_to, self.stale_from].into_iter().flatten().min();
    }

    /// The variable that is the local `local`.
    fn variable_find(&self, local: u32) -> Option<&RangeVariable> {
        let found = self.variables.binary_search_by_key(&local, |variable| variable.local).ok()?;
        Some(&self.variables[found])
    }

    /// The variable that is the local `local`, while its type is open.
    fn open_variable_find(&mut self, local: u32) -> Option<&mut RangeVariable> {
        let found = self.variables.binary_search_by_key(&local, |variable| variable.local).ok()?;
        Some(&mut self.variables[found]).filter(|variable| variable.is_open)
    }
}

/// The body that `check` gives once the types of the ranges in it are known. Each time the first variable whose type was
/// not known becomes so, and mostly all do. Only the last check records what it has `seen`.
pub(super) fn range_types_settle<'read, Check>(has_variables: bool, seen: Seen<'read>, check: Check) -> CheckedBody
where
    Check: Fn(RangeVariables, Seen<'read>) -> BodyRead,
{
    let mut ranges = RangeVariables::new();
    if !has_variables {
        return check(ranges, seen).0;
    }
    loop {
        let (body, mut found) = check(ranges, Seen::NOTHING);
        found.told.sort_unstable_by_key(|told| told.range);
        ranges = RangeVariables { known_count: found.told.len(), told: found.told, ..RangeVariables::new() };
        if found.is_outdated {
            // What the outdated body asked for is no question of the body.
            refusal_take();
            continue;
        }
        if seen.is_recording() {
            return check(ranges, seen).0;
        }
        return body;
    }
}

impl BodyChecker<'_> {
    /// Checks the value of a `let`, which as that of the walk of a `for` over an untyped range gives the range its type:
    /// the sides of the range are of the type told, `integer_default` while they are checked.
    pub(super) fn walk_check(&mut self, name: NodeIndex, value: NodeIndex, declared: Option<Type>) -> u32 {
        let Some(range) = self.range_open(name, value) else { return self.expression_check(value, declared) };
        let known = &self.ranges.told[..self.ranges.known_count];
        let told = known.binary_search_by_key(&range, |told| told.range).ok().map(|found| known[found].written);
        self.ranges.bound_next = Some(BoundNext { range, mark: self.view.mark(name), is_open: told.is_none() });
        let around = std::mem::replace(&mut self.integer_default, told.unwrap_or(Type::scalar(Scalar::S32)));
        let checked = self.expression_check(value, declared);
        self.integer_default = around;
        checked
    }

    /// The operator of the range of untyped integers that a `for` walks by the `let` of `name`, `None` for any other.
    fn range_open(&self, name: NodeIndex, walk: NodeIndex) -> Option<u32> {
        if !self.view.expanded?.binds_variable(self.view.mark(name)) {
            return None;
        }
        let member = Some(walk).filter(|&walk| self.view.kind(walk) == NodeKind::Call)?;
        let member = self.view.slot(member, 0).filter(|&member| self.view.kind(member) == NodeKind::Member)?;
        let range = self.unwrapped(self.view.slot(member, 0)?);
        let root = Some(range).filter(|&range| self.view.kind(range) == NodeKind::Chain)?;
        let Folded::Operator(index) = self.folded.root(root)?.get() else { return None };
        let range = self.folded.nodes[index as usize];
        let is_untyped_integer = |side: FoldRef| {
            side.get() == Folded::Absent
                || self.is_fold_untyped(side) && self.literal_default(side) == Some(Type::scalar(Scalar::S32))
        };
        let is_open = matches!(self.view.token_text(range.operator), ".." | "..=")
            && is_untyped_integer(range.left)
            && is_untyped_integer(range.right);
        is_open.then_some(index)
    }

    /// Takes the local that a pattern binds as the variable of the `for` whose walk was read last.
    pub(super) fn range_variable_bind(&mut self, name: NodeIndex, local: u32) {
        let Some(BoundNext { range, mark, is_open }) = self.ranges.bound_next else { return };
        if self.view.expanded.is_some_and(|expanded| expanded.is_variable(mark, name)) {
            self.ranges.bound_next = None;
            let names_from = row_count(self.names.len()) + 1;
            let variable = RangeVariable { range, local, names_from, is_open, told_before_read: None };
            self.ranges.variables.started().push(variable);
        }
    }

    /// The local of an open variable that a node names.
    fn range_variable_named(&self, node: NodeIndex) -> Option<u32> {
        if self.ranges.variables.is_empty() || self.view.kind(node) != NodeKind::Identifier {
            return None;
        }
        let Binding::Local(local) = self.local_find(node)? else { return None };
        self.is_range_variable_open(local).then_some(local)
    }

    fn is_range_variable_open(&self, local: u32) -> bool {
        self.ranges.variable_find(local).is_some_and(|variable| variable.is_open)
    }

    /// A read of a variable whose type is open, as a value that its place gives one.
    pub(super) fn range_variable_open(&mut self, node: NodeIndex) -> Option<Argument> {
        let local = self.range_variable_named(node)?;
        Some(Argument::Group(self.group_push(OpenGroup::RangeVariable { node, local })))
    }

    /// Whether an argument is an open value that reads such a variable.
    pub(super) fn reads_range_variable(&self, argument: Argument) -> bool {
        let Argument::Group(group) = argument else { return false };
        matches!(self.open_values.groups[group as usize], OpenGroup::RangeVariable { .. })
            || self.group_parts(group).iter().any(|part| self.reads_range_variable(part.argument))
    }

    /// Whether a read of the variable `local` takes the type `wanted`: any integer's until a use told its own.
    pub(super) fn range_variable_takes(&self, local: u32, wanted: Type) -> bool {
        match self.is_range_variable_open(local) {
            true => wanted.as_number(self.db).is_some_and(|scalar| scalar.is_integer()),
            false => {
                let written = self.body.locals[local as usize].local_type;
                self.value_bind(wanted, written, &mut Vec::new()).is_some()
            }
        }
    }

    /// The row of a read that waited for its type. `written` is an integer type that its place wants, if it wants one.
    pub(super) fn range_variable_build(&mut self, node: NodeIndex, local: u32, written: Option<Type>) -> u32 {
        let wanted = written.filter(|wanted| !self.ranges.is_default && !wanted.is_error());
        if let Some(wanted) = wanted.filter(|&wanted| self.range_variable_takes(local, wanted)) {
            self.range_variable_type(local, wanted);
        }
        let place = self.local_place(local);
        let local_type = self.body.locals[local as usize].local_type;
        self.seen_at(node).local(self.view.token_span(node), local, local_type, false);
        self.push(Expression::Read(place), local_type)
    }

    /// Gives an open variable the type of its first use whose place wants one. What was told since the variable was read
    /// as an `s32` may follow from that read, and is asked anew.
    fn range_variable_type(&mut self, local: u32, written: Type) {
        let Some(variable) = self.ranges.open_variable_find(local) else { return };
        variable.is_open = false;
        let RangeVariable { range, names_from, told_before_read, .. } = *variable;
        let is_changed = written != Type::scalar(Scalar::S32);
        if is_changed {
            self.ranges.is_outdated = true;
            self.body.locals[local as usize].local_type = written;
        }
        if self.ranges.stale_from.is_some() {
            self.ranges.stale_note(names_from);
            return;
        }
        if let Some(told) = told_before_read.filter(|_| is_changed) {
            self.ranges.told.truncate(told as usize);
            self.ranges.stale_note(names_from);
        }
        self.ranges.told.started().push(RangeType { range, written });
    }

    /// Notes that a variable was read where nothing wants a type.
    pub(super) fn range_variable_read(&mut self, local: u32) {
        let told = row_count(self.ranges.told.len());
        if let Some(variable) = self.ranges.open_variable_find(local) {
            variable.told_before_read.get_or_insert(told);
        }
    }

    /// Adds to the error just reported, that the value `read` is not of the type `wanted`, how the range that gives the
    /// value is typed.
    pub(super) fn range_type_help(&mut self, read: u32, wanted: Type) {
        if let Expression::Read(place) = self.body.expressions[read as usize] {
            self.range_type_help_at(place, wanted);
        }
    }

    /// `range_type_help` of an argument of a use.
    pub(super) fn range_argument_help(&mut self, argument: Argument, wanted: Type) {
        match argument {
            Argument::Value(read) => self.range_type_help(read, wanted),
            Argument::Place(receiver) => self.range_type_help_at(receiver.place, wanted),
            Argument::Untyped | Argument::Use(_) | Argument::Asked(_) | Argument::Group(_) => {}
        }
    }

    /// The help for what stands at `place`, certain where the type that the first use wants takes every value of `wanted`.
    fn range_type_help_at(&mut self, place: u32, wanted: Type) {
        let Place::Local(local) = self.body.places[place as usize] else { return };
        let Some(variable) = self.ranges.variable_find(local) else { return };
        if !is_integer(wanted) {
            return;
        }
        let range = self.folded.nodes[variable.range as usize];
        let side = if range.left.get() == Folded::Absent { range.right } else { range.left };
        let Some((span, number)) = self.tree_written(side) else { return };
        let is_certain = wanted.widens_to(self.body.place_types[place as usize]);
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        let typed = format!("{}.({number})", self.name(wanted));
        if let Some(error) = self.body.diagnostics.pop() {
            let help = format!("the variable took its type from its first use; type the range, `{typed}`");
            self.body.diagnostics.push(error.with_help(help).with_edit(applicability, span, typed));
        }
    }
}
