//! `switch`, R-046: its patterns with what they bind, R-212, its guards, R-276, and the check that its arms cover every
//! value. P1a's patterns are one level deep, so a value is covered by its variant, its bits or its truth alone; nested
//! patterns, ranges and those of the other types are P6's.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::control::Wanted;
use super::generics::{Members, members_of};
use super::names::{Binding, Found, name_find};
use super::{Arm, BodyChecker, Db, Expression, Guard, Pattern, SignatureKind, Type, VariantSignature};
use crate::database::{self as queries, Declaration, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::{Integer, Scalar};
use crate::layout::{LayoutKind, type_layout};
use crate::syntax::{NodeIndex, NodeKind};

/// What a scrutinee's type offers its patterns.
#[derive(Clone)]
enum Matched {
    /// A type a diagnostic reported: its patterns bind and are not judged.
    Unknown,
    Boolean,
    Integer(Scalar),
    /// A float, which no constant is a pattern of.
    Float,
    /// A union's variants, their payloads of the scrutinee's own arguments.
    Union(Arc<[VariantSignature]>),
}

impl Matched {
    fn variants(&self) -> &[VariantSignature] {
        match self {
            Self::Union(variants) => variants,
            _ => &[],
        }
    }
}

/// A pattern read: its row, `None` for one a diagnostic refused or whose scrutinee's type is unknown, and the name it
/// binds with that name's type.
struct PatternRead {
    row: Option<Pattern>,
    bound: Option<(NodeIndex, Type)>,
}

/// The values of a scrutinee the arms before one take whatever their guards say, R-046.
struct Coverage {
    /// A variant's index, an integer's bits or a truth value's.
    taken: BTreeSet<u128>,
    /// The variants among them that no value has, which no arm needs.
    empty: BTreeSet<u128>,
    /// Whether an arm takes every value.
    all: bool,
    /// Whether that arm is a `case _`, which a `switch` over a number ends in whatever stands before it.
    wildcard: bool,
    /// How many values the type has, `None` for a number.
    count: Option<usize>,
}

impl Coverage {
    /// A variant whose payload has no value cannot be built, so it is taken before the first arm, R-215.
    fn new(db: Db<'_>, matched: &Matched) -> Self {
        let variants = matched.variants();
        let empty = |variant: &VariantSignature| {
            variant.payload.is_some_and(|payload| type_layout(db, payload).kind == LayoutKind::Never)
        };
        let taken = variants.iter().enumerate().filter(|(_, variant)| empty(variant)).map(|(index, _)| index as u128);
        let count = match matched {
            Matched::Boolean => Some(2),
            Matched::Union(_) => Some(variants.len()),
            Matched::Integer(_) | Matched::Float | Matched::Unknown => None,
        };
        let empty: BTreeSet<u128> = taken.collect();
        Self { taken: empty.clone(), empty, all: false, wildcard: false, count }
    }

    /// Whether no value is left to the arms after these.
    fn is_complete(&self) -> bool {
        self.all || self.count == Some(self.taken.len())
    }

    /// Whether the arms are all their `switch` needs.
    fn is_enough(&self) -> bool {
        if self.count.is_some() { self.is_complete() } else { self.wildcard }
    }

    /// Whether a value reaches an arm whose patterns take `values`, `None` being every one, which are then taken unless
    /// it has a guard. The one `case _` a `switch` over a number ends in is never unreachable.
    fn take(&mut self, values: &[Option<u128>], guarded: bool, wildcard: bool) -> bool {
        let required = self.count.is_none() && wildcard && !guarded && !self.wildcard;
        self.wildcard |= wildcard && !guarded;
        let reached = required
            || !self.is_complete() && values.iter().any(|value| value.is_none_or(|value| !self.taken.contains(&value)));
        if !guarded {
            self.all |= values.contains(&None);
            self.taken.extend(values.iter().flatten());
        }
        reached
    }

    /// The first value of an integer type no arm takes, ascending, `None` when the arms name every one.
    fn integer_missing(&self, scalar: Scalar) -> Option<Integer> {
        let mask = u128::MAX >> (128 - scalar.bits());
        let sign = if scalar.is_signed() { 1u128 << (scalar.bits() - 1) } else { 0 };
        // One value more than are taken holds one that is not, when the type has that many.
        let ascending = (0..=self.taken.len() as u128).take_while(|&step| step <= mask);
        let bits = ascending.map(|step| step.wrapping_add(sign) & mask).find(|bits| !self.taken.contains(bits))?;
        Some(if bits & sign == 0 { Integer::positive(bits) } else { Integer::negative(bits.wrapping_neg() & mask) })
    }
}

/// The first value of a type as a pattern writes it, R-046's order; `_` for a type whose patterns are P6's.
fn value_first(db: Db<'_>, written: Type) -> String {
    match written.as_scalar() {
        Some(scalar) if scalar.is_boolean() => return "false".to_owned(),
        Some(scalar) if scalar.is_integer() => return scalar.range().0.to_string(),
        _ => {}
    }
    let Members::Variants(variants) = members_of(db, written) else { return "_".to_owned() };
    // A union that holds itself by value has no first value, and its declaration reports it.
    if matches!(type_layout(db, written).kind, LayoutKind::Cyclic | LayoutKind::TooLarge) {
        return "_".to_owned();
    }
    let built = |variant: &&VariantSignature| {
        variant.payload.is_none_or(|payload| type_layout(db, payload).kind != LayoutKind::Never)
    };
    variants.iter().find(built).map_or("_".to_owned(), |variant| variant_first(db, variant))
}

/// `variant_order`'s body: by text and, between two of one name, which is an error, in declaration order.
pub(crate) fn variant_order_build(db: Db<'_>, declaration: Declaration) -> Arc<[u32]> {
    let signature = queries::declaration_signature(db, declaration);
    let SignatureKind::Union(variants) = &signature.kind else { return Arc::default() };
    let mut order: Vec<u32> = (0..variants.len() as u32).collect();
    order.sort_by_key(|&index| name_text(db, variants[index as usize].name));
    order.into()
}

/// The index of the first variant of the declared type of that name, found by a binary search, so a `switch` with an
/// arm for each variant grows with them and not with their square.
fn variant_find(db: Db<'_>, declaration: Declaration, name: &str) -> Option<usize> {
    let signature = queries::declaration_signature(db, declaration);
    let SignatureKind::Union(variants) = &signature.kind else { return None };
    let order = queries::variant_order(db, declaration);
    let named = |index: u32| name_text(db, variants[index as usize].name);
    let first = *order.get(order.partition_point(|&index| named(index) < name))?;
    (named(first) == name).then_some(first as usize)
}

/// The index of a union's variant of that name. A union written in place has no declaration, and its variants stand in
/// the order of their names, R-253.
pub(super) fn variant_index(db: Db<'_>, union: Type, variants: &[VariantSignature], name: &str) -> Option<usize> {
    match union.as_declared(db) {
        Some((declaration, _)) => variant_find(db, declaration, name),
        None => variants.binary_search_by(|variant| name_text(db, variant.name).cmp(name)).ok(),
    }
}

/// A variant with the first value of its payload.
fn variant_first(db: Db<'_>, variant: &VariantSignature) -> String {
    let name = name_text(db, variant.name);
    variant.payload.map_or_else(|| format!(".{name}"), |payload| format!(".{name}({})", value_first(db, payload)))
}

impl BodyChecker<'_> {
    /// What a scrutinee's type offers; matching a string, a struct or through a pointer is P6's, R-212.
    fn matched(&mut self, scrutinee: Type) -> Matched {
        if scrutinee.is_error() {
            return Matched::Unknown;
        }
        if let Some(scalar) = scrutinee.as_scalar() {
            return match scalar {
                _ if scalar.is_boolean() => Matched::Boolean,
                _ if scalar.is_integer() => Matched::Integer(scalar),
                _ => Matched::Float,
            };
        }
        match members_of(self.db, scrutinee) {
            Members::Variants(variants) => Matched::Union(variants.into()),
            Members::Error => Matched::Unknown,
            Members::Fields(_) | Members::None => self.match_waits(),
        }
    }

    fn match_waits(&mut self) -> Matched {
        self.value_waits("P6");
        Matched::Unknown
    }

    /// `switch value { case ... }`, by what its place takes of it, R-061.
    pub(super) fn switch_check(&mut self, node: NodeIndex, wanted: Wanted) -> u32 {
        let Some(scrutinee) = self.view.slot(node, 0) else { return self.error_expression() };
        let condition_type = self.condition_type(node, scrutinee);
        let scrutinee = match condition_type {
            Some(boolean) => self.operand_check(scrutinee, boolean),
            None => self.expression_check(scrutinee, None),
        };
        let found = self.type_of(scrutinee);
        // A condition that never returns passes as the `b8` the template's own patterns match, R-272.
        let condition_type = condition_type.filter(|_| found.is_never(self.db));
        let (scrutinee_type, is_entered) = (condition_type.unwrap_or(found), condition_type.is_none());
        let matched = self.matched(scrutinee_type);
        let mut coverage = Coverage::new(self.db, &matched);
        let mut judged = !matches!(matched, Matched::Unknown);
        let join = self.join_open(wanted);
        let mut arms = Vec::new();
        for case in self.view.children(node).into_iter().skip(1) {
            if self.view.kind(case) != NodeKind::Case {
                continue;
            }
            let Some(arm) = self.case_check(case, scrutinee_type, &matched, is_entered, join) else {
                judged = false;
                continue;
            };
            let patterns = &self.body.patterns[arm.patterns[0] as usize..arm.patterns[1] as usize];
            let values: Vec<Option<u128>> = patterns.iter().map(|&pattern| self.body.pattern_value(pattern)).collect();
            let wildcard = arm.binding.is_none() && values.contains(&None);
            let is_reached = coverage.take(&values, arm.guards[0] != arm.guards[1], wildcard);
            // An arm a template wrote never reports, R-272: the `else` of a `let` whose pattern takes every value.
            let is_written = self.view.mark(case) == 0;
            // In an instance a payload may be empty where another instance's is not, R-215.
            let is_of_instance = !self.arguments.is_empty()
                && values.iter().all(|value| value.is_some_and(|value| coverage.empty.contains(&value)));
            if wildcard && scrutinee_type.union_variants(self.db).is_some() {
                self.wildcard_report(case);
            } else if !is_reached && !is_of_instance && is_written && judged {
                let message = "the arms before this `case` take every value it matches".to_owned();
                self.error(Code::ArmUnreachable, message, self.view.token_span(case), "no value reaches it");
            }
            arms.push(arm);
        }
        if judged && !coverage.is_enough() {
            self.uncovered_report(node, &matched, &coverage);
        }
        let start = self.body.arms.len() as u32;
        self.body.arms.extend(arms);
        self.join_close(Expression::Switch { scrutinee, arms: [start, self.body.arms.len() as u32] }, node)
    }

    /// The error of a `case _` that a user writes over an error union, whose arms name every variant, so a new one makes
    /// each `switch` decide, R-253.
    fn wildcard_report(&mut self, case: NodeIndex) {
        let Some(&pattern) = self.view.children(case).first() else { return };
        if self.view.mark(pattern) != 0 {
            return;
        }
        let message = "a `switch` over an error union names every variant, so it takes no `case _`".to_owned();
        self.error(Code::PatternInvalid, message, self.view.token_span(case), "takes the variants it does not name");
    }

    /// `b8` for the condition a template branches on, an operand of its `switch` over `true` and `false`: lazy code
    /// declares no type, so the quote's own patterns say it.
    fn condition_type(&self, node: NodeIndex, scrutinee: NodeIndex) -> Option<Type> {
        let written = self.view.mark(node);
        let first = self.view.children(node).get(1).and_then(|&case| self.view.children(case).first().copied())?;
        let is_condition = self.view.mark(scrutinee) != written
            && self.view.mark(first) == written
            && self.view.kind(first) == NodeKind::Boolean;
        is_condition.then_some(Type::scalar(Scalar::B8))
    }

    /// The error of a `switch` that leaves a value to no arm, naming the first such value as a pattern.
    fn uncovered_report(&mut self, node: NodeIndex, matched: &Matched, coverage: &Coverage) {
        let missing = match matched {
            Matched::Boolean => (!coverage.taken.contains(&0)).then_some("false").or(Some("true")).map(str::to_owned),
            Matched::Integer(_) if coverage.all => None,
            Matched::Float => None,
            Matched::Integer(scalar) => coverage.integer_missing(*scalar).map(|value| value.to_string()),
            Matched::Union(_) | Matched::Unknown => {
                let mut variants = matched.variants().iter().enumerate();
                let left = variants.find(|(index, _)| !coverage.taken.contains(&(*index as u128)));
                left.map(|(_, variant)| variant_first(self.db, variant))
            }
        };
        let message = match &missing {
            Some(missing) => format!("no arm of this `switch` takes `{missing}`"),
            None => "a `switch` over a number ends in `case _`, whatever its other arms name".to_owned(),
        };
        let mut error = Diagnostic::error(Code::SwitchUncovered, message)
            .with_primary(self.view.token_span(node), "leaves a value out");
        if matches!(matched, Matched::Integer(_)) && missing.is_some() {
            error = error.with_note("a `switch` over an integer ends in `case _ { ... }`");
        }
        self.body.diagnostics.push(error);
    }

    /// `case pattern, pattern if guard { ... }`, its bindings the names of its own block; `None` once a pattern of it
    /// or of its guard has no row.
    /// `is_entered` says whether a path reaches the arms.
    fn case_check(
        &mut self,
        case: NodeIndex,
        scrutinee: Type,
        matched: &Matched,
        is_entered: bool,
        join: usize,
    ) -> Option<Arm> {
        let children = self.view.children(case);
        let (block, patterns) = children.split_last()?;
        let (guard, patterns) = match patterns.split_last() {
            Some((guard, patterns)) if self.view.kind(*guard) == NodeKind::Guard => (Some(*guard), patterns),
            _ => (None, patterns),
        };
        let scope = self.scope_open();
        let read: Vec<PatternRead> =
            patterns.iter().map(|&pattern| self.pattern_read(pattern, scrutinee, matched)).collect();
        let rows: Option<Vec<Pattern>> = read.iter().map(|pattern| pattern.row).collect();
        let binding = self.alternatives_bind(patterns, &read);
        let start = self.body.patterns.len() as u32;
        self.body.patterns.extend(rows.iter().flatten());
        let patterns = [start, self.body.patterns.len() as u32];
        let ended_before = std::mem::replace(&mut self.path_ended, false);
        let guards = guard.map_or(Some([0, 0]), |guard| self.guard_check(guard));
        let guard_ended = std::mem::replace(&mut self.path_ended, ended_before);
        let block = if guard_ended || !is_entered {
            // No path enters the block of an arm whose guard or scrutinee never gives an answer, R-060.
            self.block_apart(*block, join)
        } else {
            self.block_statements(*block, join)
        };
        self.scope_close(scope);
        rows.and(guards).map(|guards| Arm { patterns, guards, binding, block })
    }

    /// The local of the one name an arm's patterns bind: each of them binds it, of one type, R-212.
    fn alternatives_bind(&mut self, nodes: &[NodeIndex], read: &[PatternRead]) -> Option<u32> {
        // A refused pattern's name has no type, so another's stands before it.
        let mut binders = nodes.iter().zip(read).filter(|(_, pattern)| pattern.bound.is_some());
        let refused = binders.clone().next();
        let (first_node, first) = binders.find(|(_, pattern)| pattern.row.is_some()).or(refused)?;
        let (name_node, bound) = first.bound?;
        let name = self.view.token_text(name_node);
        for (&node, pattern) in nodes.iter().zip(read).filter(|(node, _)| *node != first_node) {
            if first.row.is_none() || pattern.row.is_none() {
                continue;
            }
            let message = match pattern.bound {
                None => format!("this pattern binds no `{name}`, which another of its `case` binds"),
                Some((other, _)) if self.view.token_text(other) != name => {
                    format!("this pattern binds `{}` and not `{name}`", self.view.token_text(other))
                }
                Some((_, other)) if other != bound && !other.is_error() && !bound.is_error() => {
                    format!("this pattern binds `{name}` as `{}` and not as `{}`", self.name(other), self.name(bound))
                }
                Some(_) => continue,
            };
            let at = pattern.bound.map_or_else(|| self.view.span(node), |(other, _)| self.view.token_span(other));
            let error = Diagnostic::error(Code::PatternInvalid, message)
                .with_primary(at, "every pattern of a `case` binds the same names")
                .with_secondary(self.view.token_span(name_node), format!("`{name}` is a `{}`", self.name(bound)));
            self.body.diagnostics.push(error);
        }
        Some(self.pattern_bind(name_node, bound))
    }

    fn pattern_bind(&mut self, name: NodeIndex, bound: Type) -> u32 {
        let local = self.local_push(bound, false);
        self.name_bind(name, Binding::Local(local));
        local
    }

    /// A guard's conditions and `let` entries, each reading the names of the ones before it, R-276; `None`
    /// once a pattern of it has no row.
    fn guard_check(&mut self, guard: NodeIndex) -> Option<[u32; 2]> {
        let mut entries = Vec::new();
        let mut refused = false;
        for entry in self.view.children(guard) {
            if self.view.kind(entry) != NodeKind::LetOperand {
                let condition = self.expression_check(entry, Some(Type::scalar(Scalar::B8)));
                entries.push(Guard::Condition(condition));
                continue;
            }
            let (Some(pattern), Some(value)) = (self.view.slot(entry, 0), self.view.slot(entry, 1)) else { continue };
            let value = self.expression_check(value, None);
            let value_type = self.type_of(value);
            let matched = self.matched(value_type);
            let read = self.pattern_read(pattern, value_type, &matched);
            let binding = read.bound.map(|(name, bound)| self.pattern_bind(name, bound));
            match read.row {
                Some(pattern) => entries.push(Guard::Let { value, pattern, binding }),
                None => refused = true,
            }
        }
        let start = self.body.guards.len() as u32;
        self.body.guards.extend(entries);
        (!refused).then_some([start, self.body.guards.len() as u32])
    }

    fn pattern_refuse(&mut self, message: String, span: Span, label: &str) -> PatternRead {
        self.error(Code::PatternInvalid, message, span, label);
        PatternRead { row: None, bound: None }
    }

    /// A pattern over a value of type `scrutinee`: `_`, a name that binds the value, a variant or a constant.
    fn pattern_read(&mut self, node: NodeIndex, scrutinee: Type, matched: &Matched) -> PatternRead {
        match self.view.kind(node) {
            NodeKind::Identifier if self.view.token_text(node) == "_" => {
                PatternRead { row: Some(Pattern::Any), bound: None }
            }
            NodeKind::Identifier if !self.names_number(node) => {
                PatternRead { row: Some(Pattern::Any), bound: Some((node, scrutinee)) }
            }
            NodeKind::EnumLiteral => self.variant_read(node, None, scrutinee, matched),
            NodeKind::Call => match self.view.slot(node, 0) {
                Some(callee) if self.view.kind(callee) == NodeKind::EnumLiteral => {
                    self.variant_read(callee, self.view.slot(node, 1), scrutinee, matched)
                }
                _ => self.pattern_refuse(
                    "a pattern is no call; compare the value in a guard, `case value if value == ...`".to_owned(),
                    self.view.span(node),
                    "no pattern",
                ),
            },
            NodeKind::Number | NodeKind::Boolean | NodeKind::Identifier | NodeKind::Member | NodeKind::Paren => {
                self.constant_read(node, scrutinee, matched)
            }
            NodeKind::Chain if self.is_literal(node) => self.constant_read(node, scrutinee, matched),
            _ => harness::not_supported("P6"),
        }
    }

    /// Whether a name is a number's constant, which a pattern matches by value, R-212, instead of binding the name.
    fn names_number(&self, node: NodeIndex) -> bool {
        let name = self.view.token_text(node);
        let Found::Declarations(named) = name_find(self.db, self.scope_at(node), name) else { return false };
        self.local_find(node).is_none()
            && matches!(
                queries::declaration_signature(self.db, named.first()).kind,
                SignatureKind::Integer { .. } | SignatureKind::Float { .. }
            )
    }

    /// `.name`, which matches whatever the payload, or `.name(pattern)`, whose pattern binds the payload or is `_`.
    fn variant_read(
        &mut self,
        node: NodeIndex,
        arguments: Option<NodeIndex>,
        scrutinee: Type,
        matched: &Matched,
    ) -> PatternRead {
        let (name, span) = self.member_name(node);
        let inner = arguments.map(|arguments| self.view.children(arguments));
        let binder = match inner.as_deref() {
            Some(&[inner]) if self.view.kind(inner) == NodeKind::Identifier => {
                (self.view.token_text(inner) != "_").then_some(inner)
            }
            _ => None,
        };
        // A name a refused pattern binds still stands for its block, so its uses are not reported too.
        let refused = PatternRead { row: None, bound: binder.map(|binder| (binder, Type::ERROR)) };
        if matches!(matched, Matched::Unknown) {
            return refused;
        }
        let variants = matched.variants();
        let Some(index) = variant_index(self.db, scrutinee, variants, name) else {
            let message = format!("`{}` has no variant `{name}`", self.name(scrutinee));
            self.error(Code::PatternInvalid, message, span, "no such variant");
            return refused;
        };
        let row = Some(Pattern::Variant(index as u32));
        let (Some(arguments), Some(inner)) = (arguments, inner) else { return PatternRead { row, bound: None } };
        let Some(payload) = variants[index].payload else {
            let message = format!("`.{name}` carries no payload, so its pattern is `.{name}`");
            self.error(Code::PatternInvalid, message, self.view.span(arguments), "no payload to match");
            return refused;
        };
        match inner.as_slice() {
            [inner] if self.view.kind(*inner) == NodeKind::Identifier => {
                if self.view.token_text(*inner) != "_" && self.names_number(*inner) {
                    self.value_waits("P6");
                    return refused;
                }
                PatternRead { row, bound: binder.map(|binder| (binder, payload)) }
            }
            [_] => harness::not_supported("P6"),
            _ => {
                let message = format!("`.{name}` carries one payload, so its pattern takes one, `.{name}(value)`");
                self.pattern_refuse(message, self.view.span(arguments), "one pattern goes here")
            }
        }
    }

    /// A literal or a named constant, matched by value, in the scrutinee's type.
    fn constant_read(&mut self, node: NodeIndex, scrutinee: Type, matched: &Matched) -> PatternRead {
        if matches!(matched, Matched::Unknown) {
            return PatternRead { row: None, bound: None };
        }
        let ended_before = self.path_ended;
        let reported = self.body.diagnostics.len();
        let checked = self.expression_check(node, Some(scrutinee));
        self.path_ended = ended_before;
        let has_type = self.type_of(checked) == scrutinee;
        let row = match self.body.expressions[checked as usize] {
            Expression::Error => {
                // A name in parentheses that nothing declares stands for its block as a refused pattern's does.
                let name = self.unwrapped(node);
                let unknown = self.view.kind(name) == NodeKind::Identifier
                    && self.local_find(name).is_none()
                    && matches!(
                        name_find(self.db, self.scope_at(name), self.view.token_text(name)),
                        Found::Nothing { .. }
                    );
                let bound = unknown.then_some((name, Type::ERROR));
                return PatternRead { row: None, bound };
            }
            Expression::Integer(index) if has_type => Some(Pattern::Integer(index)),
            Expression::Boolean(value) if has_type => Some(Pattern::Boolean(value)),
            Expression::Float(_) if has_type => {
                let message = "no float is a pattern, `-0.0` and NaN making it ambiguous; compare it in a guard, \
                               `case value if value == ...`";
                return self.pattern_refuse(message.to_owned(), self.view.span(node), "a float");
            }
            // Its type or a part of it is the error; without one, as for a pointer to the type, the value is.
            _ if self.body.diagnostics.len() > reported => None,
            _ => {
                let message =
                    "a pattern is a constant; compare any other value in a guard, `case value if value == ...`";
                return self.pattern_refuse(message.to_owned(), self.view.span(node), "no constant");
            }
        };
        if row.is_some() {
            self.expression_take(checked);
        }
        PatternRead { row, bound: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(count: Option<usize>) -> Coverage {
        Coverage { taken: BTreeSet::new(), empty: BTreeSet::new(), all: false, wildcard: false, count }
    }

    #[test]
    fn an_arm_is_reached_until_the_arms_before_it_take_its_values() {
        let mut two = coverage(Some(2));
        assert!(two.take(&[Some(1)], true, false), "a guarded arm takes nothing");
        assert!(two.take(&[Some(1)], false, false));
        assert!(!two.take(&[Some(1)], false, false), "`true` is taken");
        assert!(two.take(&[Some(1), Some(0)], false, false), "`false` is not");
        assert!(two.is_complete() && !two.take(&[None], false, true), "a closed type is covered without `case _`");
        let mut open = coverage(None);
        assert!(open.take(&[Some(1)], false, false) && !open.is_complete());
        assert!(open.take(&[None], true, true) && !open.is_complete());
        assert!(open.take(&[None], false, true) && open.is_complete());
        assert!(
            !open.take(&[None], false, false)
                && !open.take(&[None], false, true)
                && !open.take(&[Some(7)], false, false)
        );
    }

    /// R-046: a `switch` over an integer ends in one `case _`, which the arms before it may leave without a value.
    #[test]
    fn an_integer_needs_its_wildcard_and_only_one() {
        let mut named = coverage(None);
        assert!(named.take(&[None], false, false), "a name takes every value");
        assert!(named.is_complete() && !named.is_enough());
        assert!(named.take(&[None], false, true) && named.is_enough(), "the `case _` it still needs");
        assert!(!named.take(&[None], false, true), "a second one");
    }

    #[test]
    fn the_first_missing_integer_ascends_from_the_smallest() {
        let missing = |scalar: Scalar, taken: &[u128]| {
            let mut coverage = coverage(None);
            coverage.taken.extend(taken);
            coverage.integer_missing(scalar).map(|value| value.to_string())
        };
        assert_eq!(missing(Scalar::U8, &[]).as_deref(), Some("0"));
        assert_eq!(missing(Scalar::U8, &[0, 1, 3]).as_deref(), Some("2"));
        assert_eq!(missing(Scalar::S8, &[]).as_deref(), Some("-128"));
        assert_eq!(missing(Scalar::S8, &[0x80, 0x81]).as_deref(), Some("-126"));
        assert_eq!(missing(Scalar::U128, &[0]).as_deref(), Some("1"));
        assert_eq!(missing(Scalar::S128, &[1 << 127]).as_deref(), Some("-170141183460469231731687303715884105727"));
        let negatives: Vec<u128> = (0x80..=0xff).collect();
        assert_eq!(missing(Scalar::S8, &negatives).as_deref(), Some("0"));
        let every: Vec<u128> = (0..=0xff).collect();
        assert_eq!(missing(Scalar::U8, &every), None);
        assert_eq!(missing(Scalar::S8, &every), None);
    }
}
