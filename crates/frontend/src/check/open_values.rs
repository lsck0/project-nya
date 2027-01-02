//! Values whose type their place says, R-061, R-261: an untyped literal, and a tuple, a block, a `switch` or an `if` made
//! of such values, and an operator over such branches. For an argument, the value of a branch and a part of a tuple:
//!
//! 1. `argument_read` checks what has a type of its own, once, and leaves what is open: a tuple by `tuple_read`, what
//!    gives its value by branches by `control_read`, whose join is closed by `join_values_close`, and an operator by
//!    `untyped_operator_open`.
//! 2. `open_passes` answers whether an open value takes a type, `open_default` which one it has where nothing says one,
//!    and `parts_bind` which types the typed parts of a tuple bind.
//! 3. `open_value` makes the rows of an open value, once, now that its type is known.
//!
//! The value of a branch stands in its block before its type is known, so its row is kept free and filled by step 3.

use super::control::Wanted;
use super::names::Scope;
use super::union_conversions::wrap_plans_find;
use super::uses::{Argument, Passing, Scratch, row_count};
use super::{Block, BodyChecker, Db, Expression, Statement, Type};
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
    pub(super) fn group(node: FoldRef, group: u32) -> Self {
        Self { node, argument: Argument::Group(group) }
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

/// Several values that are open as one, by a range of `OpenValues::parts` or of `OpenValues::branches`: a tuple, the
/// operands of the token `operator` of the language, or branches. An operator keeps its `default`, `None` for a shift
/// and an operator over one, R-116, and the local of the first `variable` of an untyped range that it reads.
#[derive(Clone, Copy)]
pub(super) enum OpenGroup {
    Tuple { parts: [u32; 2] },
    Operator { operator: NodeIndex, operands: [u32; 2], default: Option<Type>, variable: Option<u32> },
    Branches(OpenBranches),
    RangeVariable { node: NodeIndex, local: u32 },
}

/// Branches whose `values` meet in the row `joined`, those of an `and` or an `or` where it `is_logic`. `held` is the
/// `switch` over a string that the block `joined` holds as its value, and `joined` itself for any other, and both rows
/// have one type. `found` is the type of the first typed one, which waits only as the value of another branch, for a
/// `.name` beside it, R-120, and `variable` the local of the first variable of an untyped range in them, R-261.
#[derive(Clone, Copy)]
pub(super) struct OpenBranches {
    pub(super) joined: u32,
    pub(super) held: u32,
    pub(super) values: [u32; 2],
    pub(super) found: Option<BranchFound>,
    pub(super) is_logic: bool,
    pub(super) variable: Option<u32>,
}

/// The values of a body that wait for a type: the tuples, the operators and the branches as `groups`, the `parts` of
/// those tuples and operators, the values of those `branches`, and the values of joins still open, `unjoined`.
pub(super) struct OpenValues {
    pub(super) parts: Scratch<OpenPart>,
    pub(super) groups: Scratch<OpenGroup>,
    branches: Scratch<BranchValue>,
    pub(super) unjoined: Scratch<BranchValue>,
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
    /// Keeps branches that wait as one.
    pub(super) fn branches_push(&mut self, mut branches: OpenBranches) {
        let parts: Scratch<OpenPart> = self.branches(branches.values).iter().map(|value| value.part).collect();
        self.range_variables_join(&parts);
        branches.variable = parts.iter().find_map(|part| self.range_variable_in(part.argument));
        self.open_values.groups.started().push(OpenGroup::Branches(branches));
    }

    /// Makes the block `outer` the row in which the branches that wait in the row `held` meet, `held` being its value.
    pub(super) fn branches_hold(&mut self, held: u32, outer: u32) {
        if let Some(OpenGroup::Branches(branches)) = self.open_values.groups.last_mut()
            && branches.joined == held
        {
            branches.joined = outer;
        }
    }

    /// Keeps the parts of a tuple or the operands of an operator, and gives the range they stand in.
    pub(super) fn parts_push(&mut self, parts: &[OpenPart]) -> [u32; 2] {
        let start = row_count(self.open_values.parts.len());
        self.open_values.parts.started().extend_from_slice(parts);
        [start, row_count(self.open_values.parts.len())]
    }

    pub(super) fn group_push(&mut self, group: OpenGroup) -> u32 {
        self.open_values.groups.started().push(group);
        row_count(self.open_values.groups.len()) - 1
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
            if let Some(read) = self.range_variable_open(node) {
                return read;
            }
            if self.is_control(node) {
                return self.control_read(node, Wanted::Value(None));
            }
        }
        self.argument_alone_read(argument)
    }

    /// A part of a tuple or the value of a branch. A function of one type is a value of that type there, since no `$`
    /// parameter takes it out of either; one that its place chooses, of several or a generic one, is open.
    fn part_read(&mut self, node: FoldRef) -> OpenPart {
        let argument = self.argument_read(node);
        self.part_read_as(node, argument)
    }

    fn part_read_as(&mut self, node: FoldRef, mut argument: Argument) -> OpenPart {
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
        let parts: Scratch<OpenPart> = nodes.into_iter().map(|part| self.part_read(part.into())).collect();
        if parts.iter().any(|part| self.is_part_in_error(*part)) {
            return Argument::Value(self.error_expression());
        }
        let is_typed = parts.iter().all(|part| matches!(part.argument, Argument::Value(_)));
        let parts = self.parts_push(&parts);
        let argument = Argument::Group(self.group_push(OpenGroup::Tuple { parts }));
        if is_typed {
            return Argument::Value(self.open_value(OpenPart { node: FoldRef::syntax(node), argument }, None));
        }
        argument
    }

    /// A block, a `switch` or an `if` as a value whose place says no type.
    fn control_read(&mut self, node: NodeIndex, wanted: Wanted) -> Argument {
        let around = self.seen.form_begin(|| self.view.span(node));
        let joined = self.control_check(node, wanted);
        self.seen.form_end(around);
        if let Some(open) = self.branches_open(joined) {
            return open;
        }
        self.seen_at(node).typed(|| self.view.span(node), self.type_of(joined));
        self.path_ended |= self.type_of(joined).is_never(self.db);
        Argument::Value(joined)
    }

    /// The branches that meet in a row just made, where they wait.
    pub(super) fn branches_open(&self, joined: u32) -> Option<Argument> {
        let last = self.open_values.groups.len().checked_sub(1)?;
        let is_joined = matches!(self.open_values.groups[last], OpenGroup::Branches(last) if last.joined == joined);
        is_joined.then(|| Argument::Group(row_count(last)))
    }

    /// Whether an open value of a branch means the same once its block is closed: not where a `.{ ... }` in it is still
    /// to be checked and may name what the block declares, `sees_block`.
    fn is_open_past_block(&self, part: OpenPart, sees_block: bool) -> bool {
        match part.argument {
            Argument::Value(_) | Argument::Place(_) => true,
            Argument::Use(waiting) | Argument::Asked(waiting) => {
                let below = &self.uses[waiting as usize];
                let mut parts = below.nodes.iter().zip(&below.arguments);
                parts.all(|(&node, &argument)| self.is_open_past_block(OpenPart { node, argument }, sees_block))
            }
            Argument::Untyped => !sees_block || self.is_literal(part.node) || self.is_plain_word(part.node),
            Argument::Group(group) => {
                self.group_parts(group).iter().all(|&part| self.is_open_past_block(part, sees_block))
            }
        }
    }

    /// `true`, `false` or `.name` without a payload.
    fn is_plain_word(&self, node: FoldRef) -> bool {
        self.node_named(node)
            .is_some_and(|node| matches!(self.view.kind(node), NodeKind::Boolean | NodeKind::EnumLiteral))
    }

    /// The first `.name` without a payload that a branch gives, of branches in the branches too, and that `is_sought`.
    fn bare_variant_find(&self, values: [u32; 2], is_sought: &dyn Fn(OpenPart) -> bool) -> Option<OpenPart> {
        self.branches(values).iter().find_map(|&BranchValue { part, .. }| match part.argument {
            Argument::Group(group) => {
                let OpenGroup::Branches(below) = self.open_values.groups[group as usize] else { return None };
                self.bare_variant_find(below.values, is_sought)
            }
            Argument::Untyped => {
                let node = self.node_named(part.node)?;
                (self.view.kind(node) == NodeKind::EnumLiteral && is_sought(part)).then_some(part)
            }
            Argument::Value(_) | Argument::Place(_) | Argument::Use(_) | Argument::Asked(_) => None,
        })
    }

    /// Whether a part has an error of its own, which is the only one.
    fn is_part_in_error(&mut self, part: OpenPart) -> bool {
        self.argument_value(part.argument).is_some_and(|value| self.type_of(value).is_error())
            || matches!(part.argument, Argument::Untyped) && self.literal_refused(part.node)
    }

    /// The value of an argument that is one by itself.
    pub(super) fn argument_value(&self, argument: Argument) -> Option<u32> {
        if let Argument::Value(value) = argument { Some(value) } else { None }
    }

    /// The parts of a tuple, the values of branches, or the operands of an operator and of those below it, but no count
    /// that has a type.
    pub(super) fn group_parts(&self, group: u32) -> Scratch<OpenPart> {
        match self.open_values.groups[group as usize] {
            OpenGroup::RangeVariable { .. } => Scratch::new(),
            OpenGroup::Tuple { parts } => self.parts(parts).iter().copied().collect(),
            OpenGroup::Branches(OpenBranches { values, .. }) => {
                self.branches(values).iter().map(|value| value.part).collect()
            }
            OpenGroup::Operator { .. } => {
                let tree = self.operator_tree(group);
                let operands = tree.iter().flat_map(|&below| self.parts(self.operator_operands(below)));
                let is_below = |group: u32| tree.binary_search(&group).is_ok();
                let is_leaf = |part: &&OpenPart| {
                    !matches!(part.argument, Argument::Value(_))
                        && !matches!(part.argument, Argument::Group(group) if is_below(group))
                };
                operands.filter(is_leaf).copied().collect()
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
                let is_one = self.is_of_one_type(part.argument, &results);
                let is_taken = |&passing: &Passing| is_one || passing == Passing::Exact;
                return results.iter().filter_map(passes).filter(is_taken).min();
            }
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::RangeVariable { local, .. } => {
                    if self.range_variable_takes(local, wanted) {
                        return Some(Passing::Exact);
                    }
                }
                OpenGroup::Operator { .. } if !self.is_built_as(group, wanted) => {}
                // A shift of an untyped number is of an unsigned type, R-116, as a single candidate's error says.
                OpenGroup::Operator { default: None, .. } if has_choice && !self.is_shift_count(wanted) => {}
                OpenGroup::Operator { .. } | OpenGroup::Branches(_) => {
                    let parts = self.group_parts(group);
                    return passing_farthest(parts.iter().map(|&part| self.open_passes(part, wanted, has_choice)));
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
            Argument::Untyped | Argument::Place(_) => {
                if self.untyped_becomes(part.node, wanted, has_choice) {
                    return Some(Passing::Exact);
                }
            }
        }
        let wraps = |payload: Type| {
            if let Argument::Group(group) = part.argument {
                let is_other = payload != wanted && self.is_built_as(group, payload);
                return is_other && self.open_takes(part, payload, has_choice);
            }
            self.untyped_becomes(part.node, payload, has_choice)
        };
        (!wrap_plans_find(self.db, wanted, &wraps).is_empty()).then_some(Passing::Converted)
    }

    /// Whether a type is one that a group is built as: a tuple's a tuple, an operator's a number.
    fn is_built_as(&self, group: u32, written: Type) -> bool {
        match self.open_values.groups[group as usize] {
            OpenGroup::Tuple { .. } => written.tuple_parts(self.db).is_some(),
            OpenGroup::Operator { .. } => {
                let number = written.as_number(self.db).filter(|scalar| !scalar.is_boolean());
                written.is_error()
                    || number.is_some_and(|scalar| scalar.is_integer() || !self.divides_whole(Argument::Group(group)))
            }
            OpenGroup::RangeVariable { local, .. } => self.range_variable_takes(local, written),
            OpenGroup::Branches(_) => true,
        }
    }

    pub(super) fn open_takes(&self, part: OpenPart, wanted: Type, has_choice: bool) -> bool {
        self.open_passes(part, wanted, has_choice).is_some()
    }

    /// The type of an open value where nothing says one, R-261: of a call or an index the result under the defaults of
    /// its arguments, R-278, of a tuple the tuple of its parts', and of branches and operands the one that they join in.
    pub(super) fn open_default(&self, part: OpenPart) -> Option<Type> {
        match part.argument {
            Argument::Value(value) => Some(self.type_of(value)),
            Argument::Asked(waiting) | Argument::Use(waiting) => match self.uses[waiting as usize].results()[..] {
                [only] => Some(only),
                _ => self.use_default(waiting),
            },
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::RangeVariable { local, .. } => Some(self.body.locals[local as usize].local_type),
                OpenGroup::Branches(OpenBranches { is_logic: true, .. }) => Some(Type::scalar(Scalar::B8)),
                OpenGroup::Branches(OpenBranches { values, found, .. }) => {
                    let found = found.map(|found| found.written);
                    let found = found.or_else(|| self.defaults_join(self.group_parts(group).iter().copied()));
                    found.map(|found| self.branches_type(found, values))
                }
                OpenGroup::Operator { default, .. } => default,
                OpenGroup::Tuple { parts } => {
                    let defaults: Option<Vec<Type>> =
                        self.parts(parts).iter().map(|&part| self.open_default(part)).collect();
                    Some(Type::tuple(self.db, &defaults?))
                }
            },
            Argument::Untyped | Argument::Place(_) => self.literal_default(part.node),
        }
    }

    /// The types that branches with a waiting call in them may have, as the call alone would have them: those that it
    /// gives and that every other branch takes. None where no branch waits so, where a `.name` may make them a `?T`,
    /// R-120, and for what is no branches.
    pub(super) fn branches_types(&self, group: u32) -> Scratch<Type> {
        let OpenGroup::Branches(OpenBranches { values, is_logic: false, .. }) = self.open_values.groups[group as usize]
        else {
            return Scratch::new();
        };
        let types_of = |part: OpenPart| {
            if let Argument::Use(waiting) = part.argument {
                return self.uses[waiting as usize].results();
            }
            if let Argument::Group(below) = part.argument { self.branches_types(below) } else { Scratch::new() }
        };
        let parts = self.group_parts(group);
        let mut types = parts.iter().map(|&part| types_of(part)).find(|types| !types.is_empty()).unwrap_or_default();
        if !types.is_empty() && self.bare_variant_find(values, &|_| true).is_some() {
            types.clear();
        }
        types.retain(|&given| parts.iter().all(|&part| self.open_takes(part, given, true)));
        types
    }

    /// Whether an open value, or one of the values in it, `is_sought`.
    pub(super) fn holds(&self, argument: Argument, is_sought: &dyn Fn(Argument) -> bool) -> bool {
        let Argument::Group(group) = argument else { return is_sought(argument) };
        self.group_parts(group).iter().any(|part| self.holds(part.argument, is_sought))
    }

    /// The type of untyped values of which one is wanted: `f64` for whole numbers beside one that is not, else the first
    /// that a value has, where another differs and is the mistake. The variable of an untyped range has the type of its
    /// first use, which the numbers beside it take.
    pub(super) fn defaults_join<Parts>(&self, parts: Parts) -> Option<Type>
    where
        Parts: Iterator<Item = OpenPart> + Clone,
    {
        if let Some(variable) = parts.clone().find(|part| self.reads_range_variable(part.argument)) {
            return self.open_default(variable);
        }
        let [whole, broken] = [Scalar::S32, Scalar::F64].map(Type::scalar);
        let mut found: Option<Type> = None;
        for default in parts.filter_map(|part| self.open_default(part)) {
            if found.is_none() || found == Some(whole) && default == broken {
                found = Some(default);
            }
        }
        found
    }

    /// `found`, or `?found` where a branch is a `.name` that `found` has no variant of and an option has, R-120.
    fn branches_type(&self, found: Type, values: [u32; 2]) -> Type {
        let missed = self.bare_variant_find(values, &|part| !self.open_takes(part, found, true));
        let (Some(missed), Some(option)) = (missed, queries::language_item(self.db, "option")) else { return found };
        let optional = Type::declared(self.db, option, &[found]);
        if self.open_takes(missed, optional, true) { optional } else { found }
    }

    /// Binds the parameters that a pattern names from what has a type in an open value, left to right, before any
    /// literal takes its default, R-261. `false` where a typed part of a tuple does not pass.
    pub(super) fn parts_bind(&self, argument: Argument, pattern: Type, bound: &mut Vec<Option<Type>>) -> bool {
        match argument {
            Argument::Value(value) => self.value_bind(pattern, self.type_of(value), bound).is_some(),
            Argument::Use(waiting) => {
                self.results_bind(&self.uses[waiting as usize].results(), pattern, bound);
                true
            }
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                // Beside a `.name` the branches may be a `?T` of what they give.
                OpenGroup::Branches(OpenBranches { values, .. }) => {
                    self.bare_variant_find(values, &|_| true).is_some()
                        || self
                            .branches(values)
                            .iter()
                            .all(|value| self.parts_bind(value.part.argument, pattern, bound))
                }
                OpenGroup::Operator { .. } | OpenGroup::RangeVariable { .. } => true,
                OpenGroup::Tuple { .. } => {
                    let Some((parts, patterns)) = self.parts_of_pattern(argument, pattern) else { return true };
                    parts.iter().zip(&patterns).all(|(part, &pattern)| self.parts_bind(part.argument, pattern, bound))
                }
            },
            Argument::Place(_) | Argument::Untyped | Argument::Asked(_) => true,
        }
    }

    /// Binds what a pattern names from the types that a value may have, where each that passes binds the same.
    fn results_bind(&self, results: &[Type], pattern: Type, bound: &mut [Option<Type>]) {
        let mut found: Option<Scratch<Option<Type>>> = None;
        for &given in results {
            let mut tried: Scratch<Option<Type>> = bound.iter().copied().collect();
            if self.value_bind(pattern, given, &mut tried).is_none() {
                continue;
            }
            if found.as_ref().is_some_and(|found| **found != *tried) {
                return;
            }
            found = Some(tried);
        }
        if let Some(found) = found {
            bound.copy_from_slice(&found);
        }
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
        let around = self.ranges.is_default;
        self.ranges.is_default |= wanted.is_none();
        let value = self.open_value_rows(part, wanted);
        self.ranges.is_default = around;
        value
    }

    fn open_value_rows(&mut self, part: OpenPart, wanted: Option<Type>) -> u32 {
        match part.argument {
            Argument::Value(value) => value,
            Argument::Untyped => self.fold_check(part.node, wanted),
            Argument::Use(waiting) | Argument::Asked(waiting) => self.use_decide(waiting, wanted),
            Argument::Group(group) => match self.open_values.groups[group as usize] {
                OpenGroup::Tuple { parts } => {
                    let written = wanted.and_then(|wanted| self.group_type(part, group, wanted));
                    self.tuple_build(parts, written)
                }
                OpenGroup::RangeVariable { node, local } => {
                    let written = wanted.and_then(|wanted| self.group_type(part, group, wanted));
                    self.range_variable_build(node, local, written)
                }
                OpenGroup::Operator { default, .. } => {
                    let written = wanted.and_then(|wanted| self.group_type(part, group, wanted));
                    self.operator_build(group, written.or(default).or(wanted))
                }
                OpenGroup::Branches(OpenBranches { joined, held, values, .. }) => {
                    let of_branches = wanted.or_else(|| self.open_default(part));
                    // In error only where each value is, whose own error says why.
                    let filled = self.branches_fill(values, of_branches, None).unwrap_or(Type::ERROR);
                    for row in [held, joined] {
                        self.body.types[row as usize] = filled;
                        self.body.converted[row as usize] = filled;
                    }
                    joined
                }
            },
            Argument::Place(_) => panic!("a receiver is no open value"),
        }
    }

    /// The type that a group is built as where `wanted` stands, that or the payload of its `@implicit` variant, R-120.
    fn group_type(&self, part: OpenPart, group: u32, wanted: Type) -> Option<Type> {
        let takes = |payload: Type| self.is_built_as(group, payload) && self.open_takes(part, payload, false);
        match &wrap_plans_find(self.db, wanted, &takes)[..] {
            [plan] => Some(plan.built_type),
            _ => Some(wanted).filter(|&wanted| self.is_built_as(group, wanted)),
        }
    }

    /// A tuple of open parts, each into the part of the tuple `built` that it stands for.
    fn tuple_build(&mut self, parts: [u32; 2], built: Option<Type>) -> u32 {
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
        let control = self.is_branching(node).then(|| self.unwrapped(node));
        let node = FoldRef::syntax(node);
        let part = match control {
            Some(control) => {
                let argument = self.control_read(control, Wanted::Branch);
                self.part_read_as(node, argument)
            }
            None => self.part_read(node),
        };
        let sees_block = self.names.len() > self.joins[join].name_count as usize || !self.hidden_names.is_empty();
        let value = if let Argument::Value(value) = part.argument {
            value
        } else if self.is_part_in_error(part) {
            self.error_expression()
        } else if self.is_open_past_block(part, sees_block) {
            let row = self.push(Expression::Boolean(false), Type::ERROR);
            self.unjoined_push(part, row, join);
            return BranchRead { row, written: self.branch_found(part) };
        } else {
            self.open_value(part, None)
        };
        let written = self.type_of(value);
        if !written.is_never(self.db) && !written.is_error() {
            self.unjoined_push(OpenPart { node, argument: Argument::Value(value) }, value, join);
        }
        BranchRead { row: value, written: Some(written) }
    }

    fn unjoined_push(&mut self, part: OpenPart, row: u32, join: usize) {
        let value = BranchValue { part, row, scope: self.scope, join: row_count(join) };
        self.open_values.unjoined.started().push(value);
    }

    /// The type of the value of a branch, and of branches that wait the one of their first typed one.
    fn branch_found(&self, part: OpenPart) -> Option<Type> {
        if let Argument::Group(group) = part.argument {
            let OpenGroup::Branches(branches) = self.open_values.groups[group as usize] else { return None };
            return branches.found.map(|found| found.written);
        }
        self.argument_value(part.argument).map(|value| self.type_of(value))
    }

    /// Gives the open values of the branches that met in the join popped last the type `found` of a typed one, R-061, and
    /// says which type all have. They wait as one where no branch has a type, and, where they are the value of another
    /// branch, where one is a `.name`: what the other branches give says whether that is a `.none` of a `?T`, R-120.
    pub(super) fn join_values_close(&mut self, found: Option<BranchFound>, is_branch: bool) -> JoinedValues {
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
        let waits = |_: &BranchFound| !is_branch || self.bare_variant_find(values, &|_| true).is_none();
        let Some(found) = found.filter(waits) else { return JoinedValues::Open(values) };
        let joined = self.branches_type(found.written, values);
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
            // One of another type than the first has its error, `join_type`.
            let is_told = |found: BranchFound| self.branch_found(part).is_some_and(|given| given != found.written);
            if found.is_some_and(is_told) {
                continue;
            }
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

    /// Values of which one never returns, as one value of `noreturn`: those before it run, those behind it do not.
    pub(super) fn ended_value(&mut self, values: &[u32]) -> u32 {
        if values.iter().any(|&value| self.type_of(value).is_error()) {
            return self.error_expression();
        }
        let is_end = |&value: &u32| self.type_of(value).is_never(self.db);
        let end = values.iter().position(is_end).expect("one of the values never returns");
        self.unreached.extend(&values[end + 1..]);
        self.path_ended = true;
        if end == 0 {
            return values[0];
        }
        let start = row_count(self.body.statements.len());
        self.body.statements.extend(values[..end].iter().map(|&value| Statement::Expression(value)));
        self.body.blocks.push(Block { statements: [start, start + row_count(end)], value: Some(values[end]) });
        self.rows_extra.blocks += 1;
        self.rows_extra.statements += end as isize + 1;
        let block = row_count(self.body.blocks.len()) - 1;
        self.push(Expression::Block { block, target: None }, self.type_of(values[end]))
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

/// Whether a type is a number's, a distinct one included, R-033.
pub(super) fn is_number(db: Db<'_>, written: Type) -> bool {
    written.as_number(db).is_some_and(|scalar| !scalar.is_boolean())
}

/// How several values pass as one: as the farthest does, `None` where one does not.
fn passing_farthest<Passings>(mut passings: Passings) -> Option<Passing>
where
    Passings: Iterator<Item = Option<Passing>>,
{
    passings.try_fold(Passing::Exact, |farthest, passing| Some(farthest.max(passing?)))
}
