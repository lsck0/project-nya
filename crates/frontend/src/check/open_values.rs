//! Values whose type their place says, R-061, R-261: an untyped literal, and a tuple, a block, a `switch` or an `if` made
//! of such values. For an argument, the value of a branch and a part of a tuple:
//!
//! 1. `argument_read` checks what has a type of its own, once, and leaves what is open: a tuple by `tuple_read`, and
//!    what gives its value by branches by `control_read`, whose join is closed by `join_values_close`.
//! 2. `open_passes` answers whether an open value takes a type, `open_default` which one it has where nothing says one,
//!    and `parts_bind` which types the typed parts of a tuple bind.
//! 3. `open_value` makes the rows of an open value, once, now that its type is known.
//!
//! The value of a branch stands in its block before its type is known, so its row is kept free and filled by step 3.

use super::control::Wanted;
use super::names::Scope;
use super::union_conversions::wrap_plans_find;
use super::uses::{Argument, Passing, Scratch, row_count};
use super::{BodyChecker, Expression, Type};
use crate::database as queries;
use crate::diagnostic::Span;
use crate::lang::Scalar;
use crate::precedence::{FoldRef, Folded};
use crate::syntax::{NodeIndex, NodeKind};

/// An open value, or a typed one that stands among open ones.
#[derive(Clone, Copy)]
pub(super) struct OpenPart {
    pub(super) node: FoldRef,
    pub(super) argument: Argument,
}

impl OpenPart {
    pub(super) fn group(node: NodeIndex, group: u32) -> Self {
        Self { node: node.into(), argument: Argument::Group(group) }
    }
}

/// The value of a branch: the row that its block holds, the scope that the names in it are of, and the index in
/// `BodyChecker::joins` of the join that it reaches.
#[derive(Clone, Copy)]
pub(super) struct BranchValue {
    part: OpenPart,
    row: u32,
    scope: Scope,
    join: u32,
}

/// Several values that are open as one, by a range of `OpenValues::parts` or of `OpenValues::branches`; those of
/// branches meet in the row `joined`, and are of an `and` or an `or` where it `is_logic`.
#[derive(Clone, Copy)]
pub(super) enum OpenGroup {
    Tuple { parts: [u32; 2] },
    Branches { joined: u32, values: [u32; 2], is_logic: bool },
}

/// The values of a body that wait for a type: the tuples and the branches as `groups`, the `parts` of those tuples, the
/// values of those `branches`, and the values of joins that are still open, `unjoined`.
pub(super) struct OpenValues {
    parts: Scratch<OpenPart>,
    groups: Scratch<OpenGroup>,
    branches: Scratch<BranchValue>,
    unjoined: Scratch<BranchValue>,
}

impl OpenValues {
    pub(super) const fn new() -> Self {
        Self {
            parts: Scratch::unused(),
            groups: Scratch::unused(),
            branches: Scratch::unused(),
            unjoined: Scratch::unused(),
        }
    }
}

impl BodyChecker<'_> {
    /// Keeps branches that are all open as one, the value of the row `joined`.
    pub(super) fn branches_push(&mut self, joined: u32, values: [u32; 2], is_logic: bool) {
        self.open_values.groups.started().push(OpenGroup::Branches { joined, values, is_logic });
    }

    // ------------------------------------------------------------------------------------------------- what is open

    /// An argument before the choice, checked unless its parameter gives it its type.
    pub(super) fn argument_read(&mut self, argument: FoldRef) -> Argument {
        if self.is_postponed_argument(argument) {
            return Argument::Untyped;
        }
        // A template's operand has the type its parameter declares, R-272.
        let is_declared = matches!(argument.get(), Folded::Syntax(node) if self.operand_type(node).is_some());
        let inner = self.node_named(argument).filter(|&node| !is_declared && self.operand_type(node).is_none());
        if let Some(node) = inner {
            if self.view.kind(node) == NodeKind::Tuple {
                return self.tuple_read(node);
            }
            if self.is_control(node) {
                return self.control_read(node);
            }
        }
        self.argument_alone_read(argument)
    }

    /// A part of a tuple or the value of a branch. A function of one type is a value of that type there, since no `$`
    /// parameter takes it out of either; one that its place chooses, of several or a generic one, is open.
    fn part_read(&mut self, node: FoldRef) -> OpenPart {
        let mut argument = self.argument_read(node);
        if matches!(argument, Argument::Untyped) && self.is_typed_function(node) {
            argument = Argument::Value(self.fold_check(node, None));
        }
        OpenPart { node, argument }
    }

    /// Whether a value is given by branches, a template's operand aside, which has a type.
    pub(super) fn is_branching(&self, node: NodeIndex) -> bool {
        let inner = self.node_named(node.into()).filter(|&inner| self.is_control(inner));
        inner.is_some_and(|inner| [node, inner].into_iter().all(|node| self.operand_type(node).is_none()))
    }

    /// `(a, b)`, each part read by itself: a value where each has a type.
    fn tuple_read(&mut self, node: NodeIndex) -> Argument {
        let nodes = self.view.children(node);
        if nodes.len() < 2 || nodes.iter().any(|&part| self.view.kind(part) == NodeKind::Named) {
            return Argument::Value(self.tuple_check(node, None));
        }
        let mut parts: Scratch<OpenPart> = Scratch::new();
        for part in nodes {
            let node = FoldRef::syntax(part);
            parts.push(self.part_read(node));
        }
        if parts.iter().any(|part| self.is_part_in_error(*part)) {
            return Argument::Value(self.error_expression());
        }
        let is_typed = parts.iter().all(|part| matches!(part.argument, Argument::Value(_)));
        let start = row_count(self.open_values.parts.len());
        self.open_values.parts.started().extend_from_slice(&parts);
        self.open_values
            .groups
            .started()
            .push(OpenGroup::Tuple { parts: [start, row_count(self.open_values.parts.len())] });
        let argument = Argument::Group(row_count(self.open_values.groups.len()) - 1);
        if is_typed {
            return Argument::Value(self.open_value(OpenPart { node: FoldRef::syntax(node), argument }, None));
        }
        argument
    }

    /// A block, a `switch` or an `if` as a value whose place says no type.
    fn control_read(&mut self, node: NodeIndex) -> Argument {
        let around = self.seen.form_begin(|| self.view.span(node));
        let joined = self.control_check(node, Wanted::Value(None));
        self.seen.form_end(around);
        if let Some(open) = self.branches_open(joined) {
            return open;
        }
        self.seen_at(node).typed(|| self.view.span(node), self.type_of(joined));
        self.path_ended |= self.type_of(joined).is_never(self.db);
        Argument::Value(joined)
    }

    /// The branches that meet in a row just made, where all of their values are open.
    pub(super) fn branches_open(&self, joined: u32) -> Option<Argument> {
        let last = self.open_values.groups.len().checked_sub(1)?;
        let is_joined =
            matches!(self.open_values.groups[last], OpenGroup::Branches { joined: row, .. } if row == joined);
        is_joined.then(|| Argument::Group(row_count(last)))
    }

    /// Whether an open value of a branch means the same once its block is closed: not where a `.{ ... }` in it is still
    /// to be checked and may name what the block declares, `sees_block`.
    fn is_open_past_block(&self, part: OpenPart, sees_block: bool) -> bool {
        match part.argument {
            Argument::Value(_) | Argument::Place(_) | Argument::Open(_) => true,
            Argument::Use(waiting) | Argument::Asked(waiting) => {
                let below = &self.uses[waiting as usize];
                let mut parts = below.nodes.iter().zip(&below.arguments);
                parts.all(|(&node, &argument)| self.is_open_past_block(OpenPart { node, argument }, sees_block))
            }
            Argument::Untyped => !sees_block || self.is_literal(part.node) || self.is_plain_word(part.node),
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::Tuple { parts } => {
                    self.parts(parts).iter().all(|&part| self.is_open_past_block(part, sees_block))
                }
                OpenGroup::Branches { values, .. } => {
                    self.branches(values).iter().all(|value| self.is_open_past_block(value.part, sees_block))
                }
            },
        }
    }

    /// `true`, `false` or `.name` without a payload.
    fn is_plain_word(&self, node: FoldRef) -> bool {
        let node = self.node_named(node);
        node.is_some_and(|node| matches!(self.view.kind(node), NodeKind::Boolean | NodeKind::EnumLiteral))
    }

    fn is_bare_variant(&self, part: OpenPart) -> bool {
        let node = self.node_named(part.node).filter(|_| matches!(part.argument, Argument::Untyped));
        node.is_some_and(|node| self.view.kind(node) == NodeKind::EnumLiteral)
    }

    /// Whether a part has an error of its own, which is the only one.
    fn is_part_in_error(&mut self, part: OpenPart) -> bool {
        match part.argument {
            Argument::Value(value) => self.type_of(value).is_error(),
            Argument::Untyped => self.literal_refused(part.node),
            Argument::Place(_) | Argument::Open(_) | Argument::Use(_) | Argument::Asked(_) | Argument::Group(_) => {
                false
            }
        }
    }

    pub(super) fn parts(&self, range: [u32; 2]) -> &[OpenPart] {
        &self.open_values.parts[range[0] as usize..range[1] as usize]
    }

    fn branches(&self, range: [u32; 2]) -> &[BranchValue] {
        &self.open_values.branches[range[0] as usize..range[1] as usize]
    }

    // ------------------------------------------------------------------------------------------------- the questions

    /// How an open value passes to a parameter of the type `wanted`: as it is, or by a conversion, and that of a group by
    /// the farthest of its parts. `has_choice` is whether another candidate may take what `wanted` does not build.
    pub(super) fn open_passes(&self, part: OpenPart, wanted: Type, has_choice: bool) -> Option<Passing> {
        if wanted.is_error() {
            return Some(Passing::Exact);
        }
        match part.argument {
            Argument::Asked(waiting) => return self.open_use_passes(waiting, wanted),
            Argument::Value(value) => return self.value_bind(wanted, self.type_of(value), &mut Vec::new()),
            Argument::Use(waiting) => {
                let results = self.uses[waiting as usize].results();
                let passes = |&given: &Type| self.value_bind(wanted, given, &mut Vec::new());
                // One of several types passes only as it is, R-282.
                let is_taken = |&passing: &Passing| results.len() == 1 || passing == Passing::Exact;
                return results.iter().filter_map(passes).filter(is_taken).min();
            }
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::Branches { values, .. } => {
                    let values = self.branches(values).iter();
                    return passing_farthest(values.map(|value| self.open_passes(value.part, wanted, has_choice)));
                }
                OpenGroup::Tuple { parts } => {
                    let parts = self.parts(parts);
                    if let Some(taken) = wanted.tuple_parts(self.db) {
                        if taken.types(self.db).count() != parts.len() {
                            return None;
                        }
                        let taken = parts.iter().zip(taken.types(self.db));
                        return passing_farthest(taken.map(|(&part, taken)| self.open_passes(part, taken, has_choice)));
                    }
                }
            },
            Argument::Untyped | Argument::Open(_) | Argument::Place(_) => {
                if self.untyped_becomes(part, wanted, has_choice) {
                    return Some(Passing::Exact);
                }
            }
        }
        let is_tuple = matches!(part.argument, Argument::Group(_));
        let wraps = |payload: Type| {
            if is_tuple {
                return payload.tuple_parts(self.db).is_some() && self.open_takes(part, payload, has_choice);
            }
            self.untyped_fits(part.node, payload) && !(has_choice && self.is_unbuildable(part.node, payload))
        };
        (!wrap_plans_find(self.db, wanted, &wraps).is_empty()).then_some(Passing::Converted)
    }

    fn open_takes(&self, part: OpenPart, wanted: Type, has_choice: bool) -> bool {
        self.open_passes(part, wanted, has_choice).is_some()
    }

    /// The type of an open value where nothing says one, R-261: of a call the result under the defaults of its arguments,
    /// of a tuple the tuple of its parts', and of branches the one that they join in.
    pub(super) fn open_default(&self, part: OpenPart) -> Option<Type> {
        match part.argument {
            Argument::Value(value) => Some(self.type_of(value)),
            Argument::Asked(waiting) | Argument::Use(waiting) => match self.uses[waiting as usize].results()[..] {
                [only] => Some(only),
                _ => None,
            },
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::Branches { is_logic: true, .. } => Some(Type::scalar(Scalar::B8)),
                OpenGroup::Branches { values, .. } => self.branches_default(self.branches(values)),
                OpenGroup::Tuple { parts } => {
                    let defaults: Option<Vec<Type>> =
                        self.parts(parts).iter().map(|&part| self.open_default(part)).collect();
                    Some(Type::tuple(self.db, &defaults?))
                }
            },
            Argument::Untyped | Argument::Open(_) | Argument::Place(_) => self.literal_default(part.node),
        }
    }

    /// The type of untyped branches: `f64` for whole numbers beside one that is not, else the first that a branch has,
    /// where another differs and is the mistake; `?T` where a `.none` stands beside values of `T`, R-120.
    fn branches_default(&self, values: &[BranchValue]) -> Option<Type> {
        let [whole, broken] = [Scalar::S32, Scalar::F64].map(Type::scalar);
        let mut found: Option<Type> = None;
        for default in values.iter().filter_map(|value| self.open_default(value.part)) {
            if found.is_none() || found == Some(whole) && default == broken {
                found = Some(default);
            }
        }
        found.map(|found| self.branches_type(found, values))
    }

    /// `found`, or `?found` where a branch is a `.name` that `found` has no variant of and an option has, R-120.
    fn branches_type(&self, found: Type, values: &[BranchValue]) -> Type {
        let is_missed =
            |value: &BranchValue| self.is_bare_variant(value.part) && !self.open_takes(value.part, found, true);
        let missed = values.iter().find(|value| is_missed(value));
        let (Some(missed), Some(option)) = (missed, queries::language_item(self.db, "option")) else { return found };
        let optional = Type::declared(self.db, option, &[found]);
        if self.open_takes(missed.part, optional, true) { optional } else { found }
    }

    /// Binds the parameters that the pattern of a tuple names from the typed parts of an open one, left to right, `false`
    /// where one does not pass.
    pub(super) fn parts_bind(&self, argument: Argument, pattern: Type, bound: &mut Vec<Option<Type>>) -> bool {
        let Some((parts, patterns)) = self.parts_of_pattern(argument, pattern) else { return true };
        parts.iter().zip(patterns.iter()).all(|(part, &pattern)| match part.argument {
            Argument::Value(value) => self.value_bind(pattern, self.type_of(value), bound).is_some(),
            Argument::Group(_) => self.parts_bind(part.argument, pattern, bound),
            Argument::Place(_) | Argument::Untyped | Argument::Open(_) | Argument::Use(_) | Argument::Asked(_) => true,
        })
    }

    /// Binds the parameters that `pattern` still names from the default of an open value, of a tuple part by part. `None`
    /// where the default does not pass.
    pub(super) fn default_bind(&self, part: OpenPart, pattern: Type, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        let pattern = pattern.substitute_bound(self.db, bound);
        if !pattern.is_generic(self.db) {
            return Some(Passing::Exact);
        }
        if let Some((parts, patterns)) = self.parts_of_pattern(part.argument, pattern) {
            let mut farthest = Passing::Exact;
            for (&part, &pattern) in parts.iter().zip(patterns.iter()) {
                farthest = farthest.max(self.default_bind(part, pattern, bound)?);
            }
            return Some(farthest);
        }
        let Some(default) = self.open_default(part) else { return Some(Passing::Exact) };
        self.value_bind(pattern, default, bound)
    }

    /// The parts of an open tuple beside those of the pattern of one.
    fn parts_of_pattern(&self, argument: Argument, pattern: Type) -> Option<(&[OpenPart], Scratch<Type>)> {
        let Argument::Group(group) = argument else { return None };
        let OpenGroup::Tuple { parts } = self.open_values.groups[group as usize] else { return None };
        let patterns: Scratch<Type> = pattern.tuple_parts(self.db)?.types(self.db).collect();
        let parts = self.parts(parts);
        (parts.len() == patterns.len()).then_some((parts, patterns))
    }

    // ------------------------------------------------------------------------------------------------------ the rows

    /// The rows of an open value as one of the type `wanted`, or of its default where its place wants none.
    pub(super) fn open_value(&mut self, part: OpenPart, wanted: Option<Type>) -> u32 {
        let value = self.open_value_build(part, wanted);
        if let Some(wanted) = wanted {
            self.coerce_at(value, self.fold_span(part.node), wanted);
        }
        value
    }

    /// The rows of an open value whose place wants the type `wanted`, which the caller converts it into.
    pub(super) fn open_value_build(&mut self, part: OpenPart, wanted: Option<Type>) -> u32 {
        match part.argument {
            Argument::Value(value) => value,
            Argument::Untyped => self.fold_check(part.node, wanted),
            Argument::Open(open) => self.open_operator_check(open, wanted),
            Argument::Use(waiting) | Argument::Asked(waiting) => self.use_decide(waiting, wanted),
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::Tuple { parts } => self.tuple_build(part, parts, wanted),
                OpenGroup::Branches { joined, values, .. } => {
                    let of_branches = wanted.or_else(|| self.open_default(part));
                    // In error only where each value is, whose own error says why.
                    let filled = self.branches_fill(values, of_branches, None).unwrap_or(Type::ERROR);
                    self.body.types[joined as usize] = filled;
                    self.body.converted[joined as usize] = filled;
                    joined
                }
            },
            Argument::Place(_) => panic!("a receiver is no open value"),
        }
    }

    /// A tuple of open parts, each into the part of `wanted` that it stands for, or of the tuple that is the payload of
    /// its `@implicit` variant, R-120.
    fn tuple_build(&mut self, tuple: OpenPart, parts: [u32; 2], wanted: Option<Type>) -> u32 {
        let takes = |payload: Type| payload.tuple_parts(self.db).is_some() && self.open_takes(tuple, payload, false);
        let built = wanted.and_then(|wanted| match &wrap_plans_find(self.db, wanted, &takes)[..] {
            [plan] => Some(plan.built_type),
            _ => Some(wanted).filter(|wanted| wanted.tuple_parts(self.db).is_some()),
        });
        let taken: Scratch<Type> = built
            .and_then(|built| built.tuple_parts(self.db))
            .filter(|taken| taken.types(self.db).count() == (parts[1] - parts[0]) as usize)
            .map(|taken| taken.types(self.db).collect())
            .unwrap_or_default();
        let mut pairs = Vec::with_capacity(2 * (parts[1] - parts[0]) as usize);
        let mut types: Scratch<Type> = Scratch::new();
        for (index, position) in (parts[0]..parts[1]).enumerate() {
            let taken = taken.get(index).copied();
            let value = self.open_value(self.open_values.parts[position as usize], taken);
            pairs.extend([row_count(index), value]);
            types.push(taken.unwrap_or(self.type_of(value)));
        }
        if types.contains(&Type::ERROR) {
            return self.error_expression();
        }
        let written = Type::tuple(self.db, &types);
        self.struct_push(pairs, written)
    }

    // --------------------------------------------------------------------------------------------------- the branches

    /// The value of a branch whose place says no type, and the type that it has, if any. An open one leaves its row free
    /// until the other branches are known.
    pub(super) fn branch_value(&mut self, join: usize, node: NodeIndex) -> BranchRead {
        let node = FoldRef::syntax(node);
        let part = self.part_read(node);
        let sees_block = self.names.len() > self.joins[join].name_count as usize || !self.hidden_names.is_empty();
        let value = if let Argument::Value(value) = part.argument {
            value
        } else if self.is_part_in_error(part) {
            self.error_expression()
        } else if self.is_open_past_block(part, sees_block) {
            let row = self.push(Expression::Boolean(false), Type::ERROR);
            self.open_values.unjoined.started().push(BranchValue {
                part,
                row,
                scope: self.scope,
                join: row_count(join),
            });
            return BranchRead { row, written: None };
        } else {
            self.open_value(part, None)
        };
        let written = self.type_of(value);
        if !written.is_never(self.db) && !written.is_error() {
            let part = OpenPart { node, argument: Argument::Value(value) };
            self.open_values.unjoined.started().push(BranchValue {
                part,
                row: value,
                scope: self.scope,
                join: row_count(join),
            });
        }
        BranchRead { row: value, written: Some(written) }
    }

    /// Gives the open values of the branches that met in the join popped last the type `found` of a typed one, R-061, and
    /// says which type all have; `None` where no branch has a type, whose values then wait as one.
    pub(super) fn join_values_close(&mut self, found: Option<BranchFound>) -> JoinedValues {
        let join = row_count(self.joins.len());
        let start = row_count(self.open_values.branches.len());
        self.open_values.branches.started().extend(self.open_values.unjoined.iter().filter(|value| value.join == join));
        self.open_values.unjoined.retain(|value| value.join != join);
        let values = [start, row_count(self.open_values.branches.len())];
        let is_open = |value: &BranchValue| !matches!(value.part.argument, Argument::Value(_));
        if !self.branches(values).iter().any(is_open) {
            self.open_values.branches.truncate(start as usize);
            return JoinedValues::Typed(found.map(|found| found.written));
        }
        let Some(found) = found else { return JoinedValues::Open(values) };
        let joined = self.branches_type(found.written, self.branches(values));
        self.branches_fill(values, Some(joined), Some(found));
        JoinedValues::Typed(Some(joined))
    }

    /// Fills the free rows of branches with their values of the type `wanted`, and converts the typed ones into it. Where
    /// nothing says one, the first value that has a type says it for those after it. Returns the type.
    pub(super) fn branches_fill(
        &mut self,
        values: [u32; 2],
        mut wanted: Option<Type>,
        found: Option<BranchFound>,
    ) -> Option<Type> {
        let around = self.scope;
        // Where a value ends its path, its branch does, not what follows the branches.
        let path_ended = self.path_ended;
        let mut ended: Option<Type> = None;
        for index in values[0]..values[1] {
            let BranchValue { part, row, scope, .. } = self.open_values.branches[index as usize];
            self.scope = scope;
            let reported = self.body.diagnostics.len();
            let value = self.open_value(part, wanted);
            let given = self.type_of(value);
            if given.is_never(self.db) {
                ended = Some(given);
            } else if !given.is_error() {
                wanted = wanted.or(Some(given));
            }
            if value != row {
                self.row_fill(row, value);
            }
            if let Some(found) = found.filter(|_| self.body.diagnostics.len() > reported)
                && let Some(error) = self.body.diagnostics.pop()
            {
                let label = format!("this branch gives `{}`", self.name(found.written));
                self.body.diagnostics.push(error.with_secondary(found.span, label));
            }
        }
        self.scope = around;
        self.path_ended = path_ended;
        wanted.or(ended)
    }

    /// Moves a value into a row kept free for it.
    fn row_fill(&mut self, row: u32, value: u32) {
        let [to, from] = [row, value].map(|index| index as usize);
        self.body.expressions[to] = self.body.expressions[from];
        self.body.types[to] = self.body.types[from];
        self.body.converted[to] = self.body.converted[from];
        self.body.sites[to] = self.body.sites[from];
        if self.calls_mistaken.remove(&value) {
            self.calls_mistaken.insert(row);
        }
        if from + 1 == self.body.expressions.len() {
            self.expression_take(value);
            return;
        }
        self.expression_replace(value, Expression::Boolean(false), Type::scalar(Scalar::B8));
        self.unreached.push(value);
    }
}

/// The row of a branch's value, and its type where it has one.
pub(super) struct BranchRead {
    pub(super) row: u32,
    pub(super) written: Option<Type>,
}

/// The type of the first branch that has one, and where it stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct BranchFound {
    pub(super) written: Type,
    pub(super) span: Span,
}

/// What the branches of a join give: values of one type, or open ones, a range of `OpenValues::branches`.
pub(super) enum JoinedValues {
    Typed(Option<Type>),
    Open([u32; 2]),
}

/// How several values pass as one: as the farthest does, `None` where one does not.
fn passing_farthest<Passings>(mut passings: Passings) -> Option<Passing>
where
    Passings: Iterator<Item = Option<Passing>>,
{
    passings.try_fold(Passing::Exact, |farthest, passing| Some(farthest.max(passing?)))
}
