//! The variable of a `for` over a range of untyped integers, `for i in 0 .. 4`, R-261: it takes the type of its first use
//! whose place wants an integer type, and that use stands behind the range. For the body of a function or a constant:
//!
//! 1. `range_types_settle` checks the body to find the types, each variable an `s32` until a use says more, and again
//!    with the types found where one became another type.
//! 2. `range_open` finds such a `for` at the `let` of its walk, and `range_variable_bind` the variable of it.
//! 3. `range_variable_open` keeps a read of the variable as an open value, as a literal there would be one.
//! 4. `range_variable_build` makes the row of the read, and the type that its place wants the variable's.
//! 5. `range_statement_repeat` has the statement around such a loop checked again at once where the variable was read as
//!    another type before that use and the statement gives something on, so that what follows sees the right types.

use super::integers::Operand;
use super::names::Binding;
use super::open_values::{OpenBranches, OpenGroup, OpenPart};
use super::operator_uses::OperandRead;
use super::shifts::is_shift;
use super::uses::{Argument, Scratch, is_integer, row_count};
use super::{BodyChecker, BodyRead, CheckedBody, Expression, Place, Seen, Type};
use crate::diagnostic::Applicability;
use crate::exact::FoldValue;
use crate::interpret::refusal_take;
use crate::lang::Scalar;
use crate::precedence::{FoldRef, Folded};
use crate::syntax::{NodeIndex, NodeKind};

/// How often the type of a range may change while the types are found. Where a place wants what the variable has already,
/// `let x: u8 = same(i)`, and a later one another type, the two take turns, and the type of the first stands then.
const CHANGES_MAX: u32 = 15;

/// How often the type of a range may have changed for a local to follow its variable by its type alone. Of two such locals
/// that are wrong each may bring the other back, and past this none does.
const FOLLOWED_CHANGES_MAX: u32 = 4;

/// How many variables are looked through for the one a local follows: as many as loops may stand in each other.
const FOLLOWED_MAX: u32 = 256;

/// The type that the first use of its variable gives a range, and how often that was another one than before.
#[derive(Clone, Copy)]
pub(super) struct RangeType {
    written: Type,
    changes: u32,
}

/// The variable of such a range. It `is_open` until a use gives its type. `first_read` is the event of its first read
/// where nothing wants a type, and `names_from` counts the names in scope at its `for`.
#[derive(Clone, Copy)]
struct RangeVariable {
    range: u32,
    names_from: u32,
    is_open: bool,
    first_read: Option<u32>,
    closing: Option<Closing>,
}

/// How a variable got its type: the `number` of the event, the variable closed `before` it, and the type it was `read_as`
/// and the one `known` of its range until then.
#[derive(Clone, Copy)]
struct Closing {
    number: u32,
    before: Option<u32>,
    read_as: Type,
    known: Option<RangeType>,
}

/// A local of a body that is such a variable, or that `follows` one before it in the list, whose type it took while that
/// one was open, `held` of `let held := i`. `retyped` is the event that gave it its last type. Variables that stand
/// beside each other are a group: `beside` leads towards its first, which is beside itself and knows which of them was
/// `used_first`.
#[derive(Clone, Copy)]
pub(super) struct RangeLocal {
    local: u32,
    follows: Option<u32>,
    beside: u32,
    used_first: Option<u32>,
    retyped: u32,
    variable: Option<RangeVariable>,
}

/// The range whose `for` is about to bind its variable, and the mark of what that `for` wrote.
#[derive(Clone, Copy)]
struct BoundNext {
    range: u32,
    mark: u32,
    names_from: u32,
    is_open: bool,
}

/// What a statement is checked again from.
#[derive(Clone, Copy)]
pub(super) struct StatementStart {
    names: usize,
    range_locals: usize,
    diagnostics: usize,
    unjoined: usize,
    events: u32,
    path_ended: bool,
}

/// The `for` loops over untyped ranges in the body being checked. The `types` stand by the operators of the ranges, and
/// the `locals` in the order of the body's. Each variable is open, and a known type is the one it is read as until its
/// first use. The body `is_outdated` once a variable became another type than the rows before were checked with, and the
/// statement that binds a name past `stale_from` names may have to be checked again once it ends, since a read before that
/// use may have given its type on. `read_last` is the open variable that the statement read last, for what takes its type
/// beside that read. `is_default` says that the type an open value is built as is the one it has where no place wants any.
pub(super) struct RangeVariables {
    types: Scratch<Option<RangeType>>,
    locals: Scratch<RangeLocal>,
    bound_next: Option<BoundNext>,
    closed_last: Option<u32>,
    read_last: Option<u32>,
    events: u32,
    stale_from: Option<u32>,
    is_outdated: bool,
    pub(super) is_default: bool,
}

impl RangeVariables {
    pub(super) const fn new() -> Self {
        Self {
            types: Scratch::unused(),
            locals: Scratch::unused(),
            bound_next: None,
            closed_last: None,
            read_last: None,
            events: 0,
            stale_from: None,
            is_outdated: false,
            is_default: false,
        }
    }

    /// For the next check of the body, with the types found in this one.
    fn next(self) -> Self {
        let Self { types, mut locals, .. } = self;
        locals.clear();
        Self { types, locals, ..Self::new() }
    }

    pub(super) fn is_outdated(&self) -> bool {
        self.is_outdated
    }

    /// Takes another local into the list, in a group of its own.
    fn local_push(&mut self, local: u32, follows: Option<u32>, variable: Option<RangeVariable>) {
        let beside = row_count(self.locals.len());
        self.locals.started().push(RangeLocal { local, follows, beside, used_first: None, retyped: 0, variable });
    }

    /// The first variable of the group that `index` is of.
    fn group_first(&mut self, mut index: u32) -> u32 {
        loop {
            let beside = self.locals[index as usize].beside;
            if beside == index {
                return index;
            }
            let farther = self.locals[beside as usize].beside;
            self.locals[index as usize].beside = farther;
            index = farther;
        }
    }

    /// Makes the groups of two variables one. That neither is known by another type is found once the body is checked.
    fn groups_join(&mut self, left: u32, right: u32) {
        let [left, right] = [self.group_first(left), self.group_first(right)];
        self.locals[left.max(right) as usize].beside = left.min(right);
    }

    /// Gives each variable that no use gave a type that of the first use in its group, at the end of a check.
    fn groups_settle(&mut self) {
        let count = row_count(self.locals.len());
        for index in 0..count {
            let Some(number) = self.closed_number(index) else { continue };
            let first = self.group_first(index) as usize;
            let used_first = self.locals[first].used_first.and_then(|index| self.closed_number(index));
            if used_first.is_none_or(|first| number < first) {
                self.locals[first].used_first = Some(index);
            }
        }
        for index in 0..count {
            let Some(variable) = self.variable(index).copied().filter(|variable| variable.is_open) else { continue };
            let first = self.group_first(index);
            let used_first = self.locals[first as usize].used_first.and_then(|index| self.variable(index));
            let Some(found) = used_first.and_then(|used| self.type_of(used.range)) else { continue };
            let known = self.type_of(variable.range);
            if known.map_or(Type::scalar(Scalar::S32), |known| known.written) != found.written {
                let changes = known.map_or(0, |known| known.changes) + 1;
                self.types[variable.range as usize] = Some(RangeType { written: found.written, changes });
                self.is_outdated = true;
            }
        }
    }

    /// The event that closed a variable, if a use did.
    fn closed_number(&self, index: u32) -> Option<u32> {
        Some(self.variable(index)?.closing?.number)
    }

    /// The number of something that a repeated statement takes back.
    pub(super) fn event_number(&mut self) -> u32 {
        self.events += 1;
        self.events
    }

    fn type_of(&self, range: u32) -> Option<RangeType> {
        self.types.get(range as usize).copied().flatten()
    }

    fn variable(&self, index: u32) -> Option<&RangeVariable> {
        self.locals[index as usize].variable.as_ref()
    }

    fn variable_mut(&mut self, index: u32) -> Option<&mut RangeVariable> {
        self.locals[index as usize].variable.as_mut()
    }

    fn is_open(&self, index: u32) -> bool {
        self.variable(index).is_some_and(|variable| variable.is_open)
    }

    /// The place in the list of the local `local`.
    fn place_find(&self, local: u32) -> Option<u32> {
        self.locals.binary_search_by_key(&local, |held| held.local).ok().map(row_count)
    }

    /// The open variable that the local `local` is or follows.
    fn open_variable_followed(&self, local: u32) -> Option<u32> {
        let mut next = self.place_find(local);
        for _ in 0..FOLLOWED_MAX {
            let index = next?;
            if self.is_open(index) {
                return Some(index);
            }
            next = self.locals[index as usize].follows;
        }
        None
    }
}

/// The body that `check` gives once the types of the ranges in it are known: after one check that finds them, and a
/// second where one is no `s32`. A third is needed only where a variable takes its type from a loop around its own, whose
/// variable got it at the end. Only the last check records what it has `seen`, and is one more where it does.
pub(super) fn range_types_settle<'read, Check>(has_variables: bool, seen: Seen<'read>, check: Check) -> CheckedBody
where
    Check: Fn(RangeVariables, Seen<'read>) -> BodyRead,
{
    if !has_variables {
        return check(RangeVariables::new(), seen).0;
    }
    let (mut body, mut found) = check(RangeVariables::new(), Seen::NOTHING);
    found.groups_settle();
    while found.is_outdated {
        // What the outdated body asked for is no question of the body.
        refusal_take();
        (body, found) = check(found.next(), Seen::NOTHING);
        found.groups_settle();
    }
    if seen.is_recording() {
        return check(found.next(), seen).0;
    }
    body
}

impl BodyChecker<'_> {
    /// Checks the value of a `let`, which as that of the walk of a `for` over an untyped range gives the range its type:
    /// the sides of the range are of the type known, `integer_default` while they are checked.
    pub(super) fn walk_check(&mut self, name: NodeIndex, value: NodeIndex, declared: Option<Type>) -> u32 {
        let Some(range) = self.range_open(name, value) else { return self.expression_check(value, declared) };
        let known = self.ranges.type_of(range);
        let is_open = known.is_none_or(|known| known.changes < CHANGES_MAX);
        let names_from = row_count(self.names.len());
        self.ranges.bound_next = Some(BoundNext { range, mark: self.view.mark(name), names_from, is_open });
        let read_as = known.map_or(Type::scalar(Scalar::S32), |known| known.written);
        let around = std::mem::replace(&mut self.integer_default, read_as);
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
        let Some(BoundNext { range, mark, names_from, is_open }) = self.ranges.bound_next else { return };
        if self.view.expanded.is_some_and(|expanded| expanded.is_variable(mark, name)) {
            self.ranges.bound_next = None;
            let variable = Some(RangeVariable { range, names_from, is_open, first_read: None, closing: None });
            self.ranges.local_push(local, None, variable);
        }
    }

    /// The local of an open variable that a node names.
    fn range_variable_named(&self, node: NodeIndex) -> Option<u32> {
        if self.ranges.locals.is_empty() || self.view.kind(node) != NodeKind::Identifier {
            return None;
        }
        let Binding::Local(local) = self.local_find(node)? else { return None };
        self.is_range_variable_open(local).then_some(local)
    }

    fn is_range_variable_open(&self, local: u32) -> bool {
        self.ranges.place_find(local).is_some_and(|index| self.ranges.is_open(index))
    }

    /// A read of a variable whose type is open, as a value that its place gives one.
    pub(super) fn range_variable_open(&mut self, node: NodeIndex) -> Option<Argument> {
        let local = self.range_variable_named(node)?;
        Some(Argument::Group(self.group_push(OpenGroup::RangeVariable { node, local })))
    }

    /// Whether an argument is an open value that reads such a variable.
    pub(super) fn reads_range_variable(&self, argument: Argument) -> bool {
        self.range_variable_in(argument).is_some()
    }

    /// The local of the first such variable that an open value reads.
    pub(super) fn range_variable_in(&self, argument: Argument) -> Option<u32> {
        let Argument::Group(group) = argument else { return None };
        match self.open_values.groups[group as usize] {
            OpenGroup::RangeVariable { local, .. } => Some(local),
            OpenGroup::Operator { variable, .. } | OpenGroup::Branches(OpenBranches { variable, .. }) => variable,
            OpenGroup::Tuple { parts } => {
                self.parts(parts).iter().find_map(|part| self.range_variable_in(part.argument))
            }
        }
    }

    /// Puts the variables that the operands of an operator or branches read, which have one type, in one group.
    pub(super) fn range_variables_join(&mut self, parts: &[OpenPart]) {
        let mut first: Option<u32> = None;
        for part in parts {
            let local = self.range_variable_in(part.argument);
            let Some(index) = local.and_then(|local| self.ranges.open_variable_followed(local)) else { continue };
            self.ranges.groups_join(*first.get_or_insert(index), index);
        }
    }

    /// Reads an operand with a variable in it as the type that the variable has where the operand beside it is a value of
    /// another open variable, or of the same: `a == j` and `same(i) == j` behind `let a := i`. That gives no type, so it is
    /// no use, and puts the two in one group.
    pub(super) fn range_operand_close(&mut self, operands: &mut [OperandRead; 2], symbol: &str) {
        for position in 0..2 {
            let [OperandRead { operand, side }, beside] = [operands[position], operands[1 - position]];
            let Operand::Group { node, group } = operand else { continue };
            let part = OpenPart::group(node, group);
            let is_number = matches!(
                self.open_values.groups[group as usize],
                OpenGroup::RangeVariable { .. } | OpenGroup::Operator { .. }
            );
            let local = self.range_variable_in(part.argument).filter(|_| is_number && !is_shift(symbol));
            let Some(index) = local.and_then(|local| self.ranges.open_variable_followed(local)) else { continue };
            let Some(other) = self.range_variable_valued(beside.operand) else { continue };
            self.ranges.groups_join(index, other);
            let value = self.open_value(part, None);
            operands[position] = OperandRead { operand: Operand::Checked(value), side };
        }
    }

    /// The open variable that likely gives an operand its type: one that it reads itself, or else the one read last, whose
    /// type it has.
    fn range_variable_valued(&self, operand: Operand) -> Option<u32> {
        if let Operand::Checked(row) = operand {
            return self.range_variable_typed(self.range_variable_given(row), self.type_of(row));
        }
        let Operand::Use(waiting) = operand else { return None };
        let waiting = &self.uses[waiting as usize];
        let [result] = waiting.results()[..] else { return None };
        let local = waiting.arguments.iter().find_map(|&argument| self.range_variable_in(argument));
        self.range_variable_typed(local.and_then(|local| self.ranges.open_variable_followed(local)), result)
    }

    /// The variable `found`, or the one read last, where it is open and of the type `written`.
    fn range_variable_typed(&self, found: Option<u32>, written: Type) -> Option<u32> {
        let index = found.or(self.ranges.read_last)?;
        (self.ranges.is_open(index) && self.range_local_type(index) == written).then_some(index)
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

    /// Gives an open variable the type of its first use whose place wants one. Where it was read as another type before,
    /// other than by the locals that follow it, what comes of that read is of the wrong type.
    fn range_variable_type(&mut self, local: u32, written: Type) {
        let Some(index) = self.ranges.place_find(local) else { return };
        let Some(variable) = self.ranges.variable(index).copied().filter(|variable| variable.is_open) else { return };
        let read_as = self.body.locals[local as usize].local_type;
        let known = self.ranges.type_of(variable.range);
        let number = self.ranges.event_number();
        let closing = Closing { number, before: self.ranges.closed_last.replace(index), read_as, known };
        self.ranges.locals[index as usize].variable =
            Some(RangeVariable { is_open: false, closing: Some(closing), ..variable });
        let is_changed = written != read_as;
        let changes = known.map_or(0, |known| known.changes) + u32::from(is_changed);
        let types = self.ranges.types.started();
        types.resize(self.folded.nodes.len(), None);
        types[variable.range as usize] = Some(RangeType { written, changes });
        if !is_changed {
            return;
        }
        self.ranges.is_outdated = true;
        self.range_local_retype(index, written);
        if variable.first_read.is_some() {
            let from = self.ranges.stale_from.map_or(variable.names_from, |from| from.min(variable.names_from));
            self.ranges.stale_from = Some(from);
        }
    }

    fn range_local_type(&self, index: u32) -> Type {
        self.body.locals[self.ranges.locals[index as usize].local as usize].local_type
    }

    /// Gives a variable and all that follows it, which stands behind it in the list, the type `written`.
    fn range_local_retype(&mut self, index: u32, written: Type) {
        let number = self.ranges.event_number();
        for place in index as usize..self.ranges.locals.len() {
            let RangeLocal { local, follows, .. } = self.ranges.locals[place];
            let is_following = follows.is_some_and(|followed| self.ranges.locals[followed as usize].retyped == number);
            if place != index as usize && !is_following {
                continue;
            }
            self.ranges.locals[place].retyped = number;
            self.body.locals[local as usize].local_type = written;
        }
    }

    /// Notes that a variable, or a local that follows it, was read where nothing wants a type.
    pub(super) fn range_variable_read(&mut self, local: u32) {
        if self.ranges.locals.is_empty() {
            return;
        }
        let Some(index) = self.ranges.open_variable_followed(local) else { return };
        let number = self.ranges.event_number();
        let Some(variable) = self.ranges.variable_mut(index) else { return };
        variable.first_read.get_or_insert(number);
        let range = variable.range;
        if self.ranges.type_of(range).is_none_or(|known| known.changes < FOLLOWED_CHANGES_MAX) {
            self.ranges.read_last = Some(index);
        }
    }

    /// The event from which the reads of the value of a `let` count.
    pub(super) fn range_reads_start(&mut self) -> u32 {
        self.ranges.read_last = None;
        self.ranges.events
    }

    /// Has the new local `local`, whose value is the row `checked`, follow the open variable that the value reads, so that
    /// this read gives no other type on. Where the value is made of the read and has its type, that is likely to follow
    /// too, `same(i)`, and the next check of the body finds what does not.
    pub(super) fn range_variable_follow(&mut self, start: u32, checked: u32, local: u32) {
        let Some(index) = self.range_variable_given(checked).or(self.ranges.read_last) else { return };
        let is_of_type = self.range_local_type(index) == self.body.locals[local as usize].local_type;
        if !is_of_type || !self.ranges.is_open(index) {
            return;
        }
        if let Some(variable) = self.ranges.variable_mut(index) {
            variable.first_read = variable.first_read.filter(|&number| number <= start);
        }
        self.ranges.local_push(local, Some(index), None);
    }

    /// The open variable whose value a row reads, itself or by a local that follows it.
    fn range_variable_given(&self, row: u32) -> Option<u32> {
        let Expression::Read(place) = self.body.expressions[row as usize] else { return None };
        let Place::Local(local) = self.body.places[place as usize] else { return None };
        self.ranges.open_variable_followed(local)
    }

    /// Where a statement starts that `range_statement_repeat` may have checked again.
    pub(super) fn statement_start(&mut self) -> StatementStart {
        self.ranges.read_last = None;
        StatementStart {
            names: self.names.len(),
            range_locals: self.ranges.locals.len(),
            diagnostics: self.body.diagnostics.len(),
            unjoined: self.open_values.unjoined.len(),
            events: self.ranges.events,
            path_ended: self.path_ended,
        }
    }

    /// Whether the statement just checked is to be checked again, with the types found in it: the innermost one around a
    /// loop whose variable was read as another type before its first use, where it gives something on. What is wrong in
    /// any other the next check of the body puts right. All it did to the body around is taken back. The rows it made
    /// stay, since the body is outdated.
    pub(super) fn range_statement_repeat(&mut self, start: StatementStart) -> bool {
        let is_inside = self.ranges.stale_from.is_some_and(|from| from as usize >= start.names);
        if !is_inside {
            return false;
        }
        self.ranges.stale_from = None;
        if !self.statement_gives_on(start) {
            return false;
        }
        while let Some((index, closing)) = self.closed_since(self.ranges.closed_last, start) {
            self.ranges.closed_last = closing.before;
            // A type found of a loop inside the statement is what its variable is read as the next time.
            if (index as usize) < start.range_locals {
                self.range_variable_reopen(index, closing);
            }
        }
        self.ranges.locals.truncate(start.range_locals);
        self.names.truncate(start.names);
        self.body.diagnostics.truncate(start.diagnostics);
        self.open_values.unjoined.truncate(start.unjoined);
        self.joins_reopen(start.events);
        self.path_ended = start.path_ended;
        true
    }

    /// Whether what follows the statement just checked sees a type that it found: of a name it binds, of a value given to a
    /// block around it, or of a variable of a loop around it.
    fn statement_gives_on(&self, start: StatementStart) -> bool {
        self.names.len() > start.names
            || self.open_values.unjoined.len() > start.unjoined
            || self.is_join_found_since(start.events)
            || self.is_closed_around(start)
    }

    /// Whether a variable closed since the statement started is of a loop around it.
    fn is_closed_around(&self, start: StatementStart) -> bool {
        let mut next = self.ranges.closed_last;
        while let Some((index, closing)) = self.closed_since(next, start) {
            if (index as usize) < start.range_locals {
                return true;
            }
            next = closing.before;
        }
        false
    }

    /// The variable `index` and how it was closed, where that was since the statement started.
    fn closed_since(&self, index: Option<u32>, start: StatementStart) -> Option<(u32, Closing)> {
        let closing = self.ranges.variable(index?)?.closing?;
        (closing.number > start.events).then_some((index?, closing))
    }

    /// Takes back what closed a variable.
    fn range_variable_reopen(&mut self, index: u32, closing: Closing) {
        self.range_local_retype(index, closing.read_as);
        if let Some(variable) = self.ranges.variable_mut(index) {
            variable.is_open = true;
            let range = variable.range as usize;
            self.ranges.types[range] = closing.known;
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

    /// The help for what stands at `place`, certain where the type that the first use wants takes every value of `wanted`
    /// and `wanted` both ends of the range.
    fn range_type_help_at(&mut self, place: u32, wanted: Type) {
        let Place::Local(local) = self.body.places[place as usize] else { return };
        let variable = self.ranges.place_find(local).and_then(|index| self.ranges.variable(index));
        let Some(range) = variable.map(|variable| variable.range) else { return };
        let Some(scalar) = wanted.as_number(self.db).filter(|_| is_integer(wanted)) else { return };
        let range = self.folded.nodes[range as usize];
        let side = if range.left.get() == Folded::Absent { range.right } else { range.left };
        let Some((span, number)) = self.tree_written(side) else { return };
        let takes_end = |side: FoldRef| {
            side.get() == Folded::Absent
                || matches!(self.untyped_value(side), Ok(FoldValue::Number(end)) if end.integer(scalar).is_ok())
        };
        let is_certain =
            wanted.widens_to(self.body.place_types[place as usize]) && takes_end(range.left) && takes_end(range.right);
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        let typed = format!("{}.({number})", self.name(wanted));
        if let Some(error) = self.body.diagnostics.pop() {
            let help = format!("the variable took its type from its first use; type the range, `{typed}`");
            self.body.diagnostics.push(error.with_help(help).with_edit(applicability, span, typed));
        }
    }
}
