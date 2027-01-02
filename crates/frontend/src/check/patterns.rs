//! `switch`, R-046, with its patterns, R-212, and guards, R-276. `switch_check` takes the syntax and gives the row:
//!
//! 1. `scrutinee_matched` says what the scrutinee's type offers its patterns: variants, parts, numbers or booleans.
//! 2. `case_check` checks each `case`.
//!    1. `pattern_read` turns each pattern into a row, the ones nested in it into rows of their own, and gathers the
//!       names it binds.
//!    2. `alternatives_bind` holds the patterns of one `case` to the same names and declares them for the block.
//!    3. `guard_check` checks the conditions and `let` entries of the guard, and then the block is checked.
//! 3. `coverage_check` reports each arm no value reaches and the first value no arm takes, which `arms_judge` of
//!    `coverage.rs` finds.
//!
//! A constant whose signature does not hold its value, an enum's or one a call gives, is a pattern of the value that
//! `evaluated_constant_pattern` asks the interpreter for.
//!
//! A `switch` over a string is one over the index of its case, `string_switch.rs`. Ranges, the patterns of structs and a
//! string inside another pattern are P6's.

use std::collections::BTreeMap;
use std::sync::Arc;

use harness::intern::NameId;

use super::control::Wanted;
use super::coverage::{Judgement, Missing, NamedValues, ROWS_MAX};
use super::enums::{EnumSignature, EnumType, EnumValue, constant_bits, enum_value_named};
use super::generics::{Members, members_of};
use super::names::{self, Binding, Found, name_find};
use super::string_switch::StringSwitch;
use super::uses::row_count;
use super::{
    Arm, BodyChecker, Db, Expression, Guard, Pattern, Place, SignatureKind, Type, VariantSignature, is_meta_handle,
};
use crate::database::{self as queries, Declaration, name_text};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::layout::{LayoutKind, type_layout};
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind, TokenIndex};

/// What a scrutinee's type offers its patterns. Those of `Text`, a `String`, stand as the indices of their texts among the
/// cases.
#[derive(Clone)]
pub(super) enum Matched {
    /// A type a diagnostic reported: its patterns bind and are not judged.
    Unknown,
    Boolean,
    Integer(Scalar),
    /// A float, which no constant is a pattern of.
    Float,
    /// A union's variants, their payloads of the scrutinee's own arguments.
    Union(Arc<[VariantSignature]>),
    Enum(MatchedEnum),
    Text,
    /// A tuple, told by its parts alone.
    Tuple(Arc<[Type]>),
    /// Any other type, whose values only `_` and a name take until its patterns arrive.
    Opaque,
}

/// An enum whose values the coverage check takes by their index, and an open one's others by the index after the last.
#[derive(Clone)]
pub(super) struct MatchedEnum {
    pub(super) signature: EnumSignature,
    /// The index of each named value, by its bits.
    indexes: Arc<BTreeMap<u128, u32>>,
}

impl MatchedEnum {
    fn new(signature: EnumSignature) -> Self {
        let indexes = signature.values.iter().zip(0..).map(|(value, index)| (value.bits, index)).collect();
        Self { signature, indexes: Arc::new(indexes) }
    }

    /// The index of the value with these bits, which an enum names when a pattern does.
    pub(super) fn index_of(&self, bits: u128) -> u128 {
        u128::from(self.indexes[&bits])
    }
}

impl Matched {
    /// How many values a pattern tells apart by themselves, 0 for a type that does not count them.
    pub(super) fn value_count(&self) -> u128 {
        match self {
            Self::Boolean => 2,
            Self::Union(variants) => variants.len() as u128,
            Self::Enum(enumeration) => {
                enumeration.signature.values.len() as u128 + u128::from(enumeration.signature.open)
            }
            Self::Tuple(_) => 1,
            Self::Integer(_) | Self::Float | Self::Text | Self::Unknown | Self::Opaque => 0,
        }
    }

    /// Whether a `switch` over the type ends in a `case _`, whatever its other arms name, R-046.
    fn is_open(&self) -> bool {
        match self {
            Self::Integer(_) | Self::Float | Self::Text => true,
            Self::Enum(enumeration) => enumeration.signature.open,
            _ => false,
        }
    }

    pub(super) fn variants(&self) -> &[VariantSignature] {
        match self {
            Self::Union(variants) => variants,
            _ => &[],
        }
    }
}

/// A name a pattern binds, with its type and its local.
#[derive(Clone, Copy)]
pub(super) struct BoundName {
    name: NodeIndex,
    written: Type,
    pub(super) local: u32,
}

/// The type of a value as written and the mutability of the pointer a pattern around it looked through.
#[derive(Clone, Copy)]
struct MatchedValue {
    written: Type,
    pointed: Option<bool>,
}

/// The names the patterns of one `case` bind: those of the first with a row that binds any, whose locals the others
/// give their values too, and those of the pattern being read.
#[derive(Default)]
pub(super) struct Names {
    first: Vec<BoundName>,
    own: Vec<BoundName>,
}

impl Names {
    /// The names of the one pattern read, with their locals.
    pub(super) fn bound(self) -> impl Iterator<Item = (NodeIndex, u32)> {
        self.own.into_iter().map(|bound| (bound.name, bound.local))
    }
}

/// A pattern of a `case` read: its row, `None` for one a diagnostic refused or whose scrutinee's type is unknown, and
/// the names it binds.
struct PatternRead {
    row: Option<Pattern>,
    bound: Vec<BoundName>,
}

/// A `case` read: its arm, and the same arm as the coverage check takes it, without the guard entries that bind the
/// names of a string's pattern, which never fail.
struct CaseRead {
    arm: Arm,
    judged: Arm,
}

/// Whether no value has the variant, since its payload has none, R-215.
pub(super) fn variant_is_empty(db: Db<'_>, variant: &VariantSignature) -> bool {
    variant.payload.is_some_and(|payload| type_layout(db, payload).kind == LayoutKind::Never)
}

/// The bytes of a value's text after which `value_first_write` writes `_` for what is left of it.
const VALUE_TEXT_MAX: usize = 400;

/// Writes the first value of a type as a pattern does, in R-046's order; `_` for what no pattern names by itself: a
/// value behind a pointer, a string, a float, the elements of a container or an open enum none of whose values stands
/// in `named`.
pub(super) fn value_first_write(db: Db<'_>, written: Type, named: &NamedValues, text: &mut String) {
    if text.len() > VALUE_TEXT_MAX {
        return text.push('_');
    }
    if let Some(parts) = written.as_tuple(db) {
        for (index, part) in parts.into_iter().enumerate() {
            text.push_str(if index == 0 { "(" } else { ", " });
            value_first_write(db, part, named, text);
        }
        return text.push(')');
    }
    match written.as_scalar() {
        Some(scalar) if scalar.is_boolean() => return text.push_str("false"),
        Some(scalar) if scalar.is_integer() => return text.push_str(&scalar.range().0.to_string()),
        _ => {}
    }
    // A type that holds itself by value has no first value, and its declaration reports it.
    if matches!(type_layout(db, written).kind, LayoutKind::Cyclic | LayoutKind::TooLarge) {
        return text.push('_');
    }
    match members_of(db, written) {
        Members::Variants(variants) => {
            let Some(variant) = variants.iter().find(|variant| !variant_is_empty(db, variant)) else {
                return text.push('_');
            };
            text.push('.');
            text.push_str(name_text(db, variant.name));
            if let Some(payload) = variant.payload {
                text.push('(');
                value_first_write(db, payload, named, text);
                text.push(')');
            }
        }
        Members::Values(signature) => {
            let counts = |value: &&EnumValue| !signature.open || named.contains(&(written.index(), value.bits));
            match signature.values.iter().find(counts) {
                Some(value) => {
                    text.push('.');
                    text.push_str(name_text(db, value.name));
                }
                None => text.push('_'),
            }
        }
        Members::Fields(fields) if !fields.is_empty() && !is_language_item(db, written) => {
            for (index, field) in fields.iter().enumerate() {
                text.push_str(if index == 0 { ".{ " } else { ", " });
                text.push_str(name_text(db, field.name));
                text.push_str(" = ");
                value_first_write(db, field.field_type, named, text);
            }
            text.push_str(" }");
        }
        _ => text.push('_'),
    }
}

/// `variant_order`'s body: by text and, between two of one name, which is an error, in declaration order.
pub(crate) fn variant_order_build(db: Db<'_>, declaration: Declaration) -> Arc<[u32]> {
    let signature = queries::declaration_signature(db, declaration);
    let names = variant_names(&signature.kind);
    let mut order: Vec<u32> = (0..names.len() as u32).collect();
    order.sort_by_key(|&index| name_text(db, names[index as usize]));
    order.into()
}

/// The names of a union's variants or an enum's values in declaration order.
fn variant_names(kind: &SignatureKind) -> Vec<NameId> {
    match kind {
        SignatureKind::Union(variants) => variants.iter().map(|variant| variant.name).collect(),
        SignatureKind::Enum(signature) => signature.values.iter().map(|value| value.name).collect(),
        _ => Vec::new(),
    }
}

/// The index of the first variant of the declared union, or value of the declared enum, of that name. It is found by a
/// binary search, so a `switch` with an arm for each grows with them and not with their square.
pub(super) fn variant_find(db: Db<'_>, declaration: Declaration, name: &str) -> Option<usize> {
    let signature = queries::declaration_signature(db, declaration);
    let name_at = |index: usize| match &signature.kind {
        SignatureKind::Union(variants) => variants[index].name,
        SignatureKind::Enum(enumeration) => enumeration.values[index].name,
        _ => panic!("only a union and an enum order their names"),
    };
    let order = queries::variant_order(db, declaration);
    let named = |index: u32| name_text(db, name_at(index as usize));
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

/// Whether the language knows the type by its mark, as it does `String` and `Slice(P)`: no pattern names its fields.
fn is_language_item(db: Db<'_>, written: Type) -> bool {
    let Some((declaration, _)) = written.as_declared(db) else { return false };
    queries::is_language_item(db, declaration)
}

/// Whether a type is an integer or a boolean, whose values the interpreter gives as bits.
fn is_counted(written: Type) -> bool {
    written.as_scalar().is_some_and(|scalar| scalar.is_integer() || scalar.is_boolean())
}

impl BodyChecker<'_> {
    /// What a type offers the patterns over it, a pointer what the type it points to does, R-212.
    pub(super) fn matched(&mut self, written: Type) -> Matched {
        if let Some(known) = self.matched.get(&written.index()) {
            return known.clone();
        }
        if let Some((pointee, _)) = written.pointee(self.db) {
            let matched = self.matched(pointee);
            self.matched.insert(written.index(), matched.clone());
            return matched;
        }
        let matched = match written.as_scalar() {
            _ if written.is_error() => Matched::Unknown,
            Some(scalar) if scalar.is_boolean() => Matched::Boolean,
            Some(scalar) if scalar.is_integer() => Matched::Integer(scalar),
            Some(_) => Matched::Float,
            None if self.is_string(written) => Matched::Text,
            None => match written.as_tuple(self.db) {
                Some(parts) => Matched::Tuple(parts.into()),
                None => match members_of(self.db, written) {
                    Members::Variants(variants) => Matched::Union(variants.into()),
                    Members::Values(signature) => Matched::Enum(MatchedEnum::new(signature)),
                    // The error stands at the type's declaration, and this body lacks the arms it leaves out.
                    Members::Error => {
                        self.error_expression();
                        Matched::Unknown
                    }
                    Members::Fields(_) | Members::Overlaid(_) | Members::None => Matched::Opaque,
                },
            },
        };
        self.matched.insert(written.index(), matched.clone());
        matched
    }

    /// What a `switch` or guard matches; a `switch` over a string is P3's, R-111, and one over a struct P6's.
    fn scrutinee_matched(&mut self, written: Type) -> Matched {
        let matched = self.matched(written);
        // Behind two pointers only `_` and a name match, and any other pattern is an error of its own.
        let is_behind_two = written.pointee(self.db).is_some_and(|(pointee, _)| pointee.is_pointer(self.db));
        if matches!(matched, Matched::Opaque) && !is_behind_two {
            let string = queries::language_item(self.db, "string");
            let is_string = string.is_some() && written.as_named(self.db) == string;
            self.value_waits(if is_string { "P3" } else { "P6" });
            return Matched::Unknown;
        }
        matched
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
        let matched = self.scrutinee_matched(scrutinee_type);
        let mut strings = self.string_switch_open(node, scrutinee);
        let join = self.join_open(wanted);
        let mut cases = Vec::new();
        let mut arms = Vec::new();
        // The arms as the coverage check takes them, where they are others.
        let mut text_arms = Vec::new();
        // The arms before the first that a diagnostic refused: what that one takes is unknown.
        let mut judged_count = None;
        let value_type = scrutinee_type.pointee(self.db).map_or(scrutinee_type, |(pointee, _)| pointee);
        let is_error_union = value_type.union_variants(self.db).is_some();
        for case in self.view.children(node).into_iter().skip(1) {
            if self.view.kind(case) != NodeKind::Case {
                continue;
            }
            match self.case_check(case, scrutinee_type, is_entered, join, strings.as_mut()) {
                Some(read) if is_error_union && self.wildcard_is_written(case, &read.arm) => {
                    self.wildcard_report(case);
                    judged_count = judged_count.or(Some(arms.len()));
                }
                Some(read) => {
                    cases.push(case);
                    arms.push(read.arm);
                    text_arms.extend(strings.is_some().then_some(read.judged));
                }
                None => judged_count = judged_count.or(Some(arms.len())),
            }
        }
        if !matches!(matched, Matched::Unknown) {
            let is_whole = judged_count.is_none();
            let judged_count = judged_count.unwrap_or(arms.len());
            let judged = if strings.is_some() { &text_arms } else { &arms };
            self.coverage_check(node, scrutinee_type, &cases[..judged_count], &judged[..judged_count], is_whole);
        }
        let start = self.body.arms.len() as u32;
        self.body.arms.extend(arms);
        let arms = [start, row_count(self.body.arms.len())];
        let Some(strings) = strings else {
            return self.join_close(Expression::Switch { scrutinee, arms }, node);
        };
        let index = self.string_case_scrutinee(&strings, node);
        let switch = self.join_close(Expression::Switch { scrutinee: index, arms }, node);
        self.string_switch_close(&strings, switch)
    }

    /// Reports each arm no value reaches and, when the arms are the whole `switch`, the first value none of them takes.
    fn coverage_check(&mut self, node: NodeIndex, scrutinee: Type, cases: &[NodeIndex], arms: &[Arm], is_whole: bool) {
        let (mut reached, missing) = match self.arms_judge(arms, scrutinee) {
            Judgement::Judged { reached, missing } => (reached, missing),
            Judgement::OverBudget => {
                let message = format!("`switch` needs more than {ROWS_MAX} coverage rows, its budget");
                let label = "its arms are too many to judge together";
                return self.error(Code::SwitchUncovered, message, self.view.token_span(node), label);
            }
        };
        // A `switch` over a number or an open enum ends in one `case _`, which stands even where the others leave it no
        // value.
        let is_open = self.matched(scrutinee).is_open();
        let wildcard = arms.iter().position(|arm| self.is_wildcard(arm));
        if let Some(wildcard) = wildcard.filter(|_| is_open) {
            reached[wildcard] = true;
        }
        // Another instance may need the arm that this one leaves without a value, R-046.
        let is_of_instance = !self.arguments.is_empty();
        for (&case, reached) in cases.iter().zip(reached) {
            // An arm a template wrote never reports, R-272: the `else` of a `let` whose pattern takes every value.
            let is_written = self.view.mark(case) == 0;
            if !reached && is_written && !is_of_instance {
                let message = "the arms before this `case` take every value it matches".to_owned();
                self.error(Code::ArmUnreachable, message, self.view.token_span(case), "no value reaches it");
            }
        }
        // No pattern names a float, so none is told missing by its value.
        let missing = missing.filter(|_| !matches!(self.matched(scrutinee), Matched::Float));
        if is_whole && (missing.is_some() || is_open && wildcard.is_none()) {
            self.uncovered_report(node, missing, is_open);
        }
    }

    /// Whether the program itself writes the `_` of a `case _`.
    fn wildcard_is_written(&self, case: NodeIndex, arm: &Arm) -> bool {
        let patterns = &self.body.patterns[arm.patterns[0] as usize..arm.patterns[1] as usize];
        let is_written = self.view.children(case).first().is_some_and(|&pattern| self.view.mark(pattern) == 0);
        is_written && patterns.contains(&Pattern::Any)
    }

    /// The error of a `case _` over an error union, whose arms name every variant, so a new one makes each `switch`
    /// decide, R-253.
    fn wildcard_report(&mut self, case: NodeIndex) {
        let message = "a `switch` over an error union names every variant, so it takes no `case _`".to_owned();
        self.error(Code::PatternInvalid, message, self.view.token_span(case), "takes the variants it does not name");
    }

    /// Whether an arm is a `case _` or a `case name` without a guard.
    fn is_wildcard(&self, arm: &Arm) -> bool {
        let patterns = &self.body.patterns[arm.patterns[0] as usize..arm.patterns[1] as usize];
        let takes_all = |pattern: &Pattern| matches!(pattern, Pattern::Any | Pattern::Bind(_));
        arm.guards[0] == arm.guards[1] && patterns.iter().any(takes_all)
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

    /// The error of a `switch` that leaves a value to no arm, or that lacks the `case _` a number's ends in.
    fn uncovered_report(&mut self, node: NodeIndex, missing: Option<Missing>, is_open: bool) {
        let has_value = missing.is_some();
        let (message, case) = match missing {
            Some(missing) => {
                let case = if is_open { "_".to_owned() } else { missing.case };
                (format!("no arm of this `switch` takes `{}`", missing.value), case)
            }
            None => {
                let message = "a `switch` over a number or an open enum ends in `case _`, whatever its other arms name";
                (message.to_owned(), "_".to_owned())
            }
        };
        let mut error = Diagnostic::error(Code::SwitchUncovered, message)
            .with_primary(self.view.token_span(node), "leaves a value out");
        if is_open && has_value {
            error = error.with_note("a `switch` over a number or an open enum ends in `case _: { ... };`");
        }
        if self.view.mark(node) == 0 {
            let (at, text) = self.case_inserted(node, &case);
            // What the new block does is the author's to say, so nothing applies the edit by itself.
            let help = format!("add `case {case}: {{ ... }};`");
            error = error.with_help(help).with_edit(Applicability::Suggested, at, text);
        }
        self.body.diagnostics.push(error);
    }

    /// A `case` as text, and the empty span before the `}` of its `switch` where it goes: on a line of its own when the
    /// `}` stands on one.
    fn case_inserted(&self, node: NodeIndex, pattern: &str) -> (Span, String) {
        let tree = self.view.tree;
        let closing = tree.last_token(node);
        let before = tree.tokens.text(TokenIndex(closing.0 - 1), self.view.source);
        let span = self.view.place(closing);
        let at = Span::new(span.file, span.start, span.start);
        let text = match before.iter().rposition(|&byte| byte == b'\n') {
            Some(line_end) if before.iter().all(u8::is_ascii_whitespace) => {
                let indentation = String::from_utf8_lossy(&before[line_end + 1..]);
                format!("    case {pattern}: {{}};\n{indentation}")
            }
            _ => format!("case {pattern}: {{}}; "),
        };
        (at, text)
    }

    /// `case pattern, pattern if guard: body;`, its bindings the names of its own body; `None` once a pattern of it
    /// or of its guard has no row. `is_entered` says whether a path reaches the arms.
    fn case_check(
        &mut self,
        case: NodeIndex,
        scrutinee: Type,
        is_entered: bool,
        join: usize,
        mut strings: Option<&mut StringSwitch>,
    ) -> Option<CaseRead> {
        let children = self.view.children(case);
        let (block, patterns) = children.split_last()?;
        let (guard, patterns) = match patterns.split_last() {
            Some((guard, patterns)) if self.view.kind(*guard) == NodeKind::Guard => (Some(*guard), patterns),
            _ => (None, patterns),
        };
        let scope = self.scope_open();
        let mut names = Names::default();
        let mut read = Vec::with_capacity(patterns.len());
        for &pattern in patterns {
            let row = match strings.as_deref_mut() {
                Some(strings) => self.string_pattern_read(pattern, strings, &mut names),
                None => self.pattern_read(pattern, scrutinee, None, &mut names),
            };
            let bound = std::mem::take(&mut names.own);
            if row.is_some() && names.first.is_empty() {
                names.first.clone_from(&bound);
            }
            read.push(PatternRead { row, bound });
        }
        let errors_before = self.body.diagnostics.len();
        self.alternatives_bind(patterns, &read);
        // A bare name that is taken was to be a constant, so what the arm takes is not known, R-142.
        let is_taken = |row: &Pattern| matches!(row, Pattern::Bind(_)) && self.body.diagnostics.len() > errors_before;
        let rows = read.iter().map(|pattern| pattern.row).collect::<Option<Vec<Pattern>>>();
        let rows = rows.filter(|rows| !rows.iter().any(is_taken));
        let start = self.body.patterns.len() as u32;
        let row_type = if strings.is_some() { Type::scalar(Scalar::U32) } else { scrutinee };
        for &row in rows.iter().flatten() {
            self.pattern_push(row, row_type);
        }
        let patterns = [start, self.body.patterns.len() as u32];
        let ended_before = std::mem::replace(&mut self.path_ended, false);
        let entries = strings.map(|strings| self.string_names_guard(strings, &names.first)).unwrap_or_default();
        let name_count = row_count(entries.len());
        let guards = self.guard_check(guard, entries);
        let guard_ended = std::mem::replace(&mut self.path_ended, ended_before);
        let block = if guard_ended || !is_entered {
            // No path enters the block of an arm whose guard or scrutinee never gives an answer, R-060.
            self.block_apart(*block, join)
        } else {
            self.block_statements(*block, join)
        };
        self.scope_close(scope);
        let arm = rows.and(guards).map(|guards| Arm { patterns, guards, block })?;
        Some(CaseRead { arm, judged: Arm { guards: [arm.guards[0] + name_count, arm.guards[1]], ..arm } })
    }

    /// Binds the names of an arm's patterns: each pattern binds the same ones, each of one type, R-212.
    fn alternatives_bind(&mut self, nodes: &[NodeIndex], read: &[PatternRead]) {
        // A refused pattern's names have no type, so another's stand before them.
        let binds_typed = |pattern: &PatternRead| pattern.row.is_some() && !pattern.bound.is_empty();
        let binds_any = |pattern: &PatternRead| !pattern.bound.is_empty();
        let Some(first_index) = read.iter().position(binds_typed).or(read.iter().position(binds_any)) else { return };
        let first = &read[first_index];
        for (index, (&node, pattern)) in nodes.iter().zip(read).enumerate() {
            if index == first_index {
                continue;
            }
            let binds_twice = self.names_bound_twice_check(&pattern.bound);
            if !binds_twice && first.row.is_some() && pattern.row.is_some() {
                self.alternative_names_check(node, &first.bound, &pattern.bound);
            }
        }
        for bound in &first.bound {
            self.name_bind(bound.name, Binding::Local(bound.local));
        }
    }

    /// Reports a name that a pattern after its `case`'s first binds twice, which `name_bind` does for the first.
    fn names_bound_twice_check(&mut self, bound: &[BoundName]) -> bool {
        let repeated = bound.iter().enumerate().find_map(|(index, again)| {
            let earlier = self.same_name(&bound[..index], again)?;
            Some((earlier.name, again.name))
        });
        let Some((earlier, again)) = repeated else { return false };
        let error = names::name_bound_twice(
            self.view.token_text(again),
            self.view.token_span(again),
            self.view.token_span(earlier),
        );
        self.body.diagnostics.push(error);
        true
    }

    /// Reports the first difference between the names a pattern binds and `expected`, those of another pattern of its
    /// `case`.
    fn alternative_names_check(&mut self, pattern: NodeIndex, expected: &[BoundName], bound: &[BoundName]) {
        let foreign = bound.iter().find(|bound| self.same_name(expected, bound).is_none());
        for &wanted in expected {
            let text = self.view.token_text(wanted.name);
            let Some(found) = self.same_name(bound, &wanted) else {
                let (message, at) = match foreign {
                    Some(foreign) => {
                        let foreign_text = self.view.token_text(foreign.name);
                        let message = format!("this pattern binds `{foreign_text}` and not `{text}`");
                        (message, self.view.token_span(foreign.name))
                    }
                    None => {
                        let message = format!("this pattern binds no `{text}`, which another of its `case` binds");
                        (message, self.view.span(pattern))
                    }
                };
                return self.alternative_names_error(message, at, wanted);
            };
            if found.written != wanted.written && !found.written.is_error() && !wanted.written.is_error() {
                let (found_type, wanted_type) = (self.name(found.written), self.name(wanted.written));
                let message = format!("this pattern binds `{text}` as `{found_type}` and not as `{wanted_type}`");
                return self.alternative_names_error(message, self.view.token_span(found.name), wanted);
            }
        }
        if let Some(foreign) = foreign {
            let text = self.view.token_text(foreign.name);
            let message = format!("this pattern binds `{text}`, which another of its `case` does not");
            self.alternative_names_error(message, self.view.token_span(foreign.name), expected[0]);
        }
    }

    fn same_name(&self, names: &[BoundName], wanted: &BoundName) -> Option<BoundName> {
        let text = self.view.token_text(wanted.name);
        names.iter().copied().find(|bound| self.view.token_text(bound.name) == text)
    }

    fn alternative_names_error(&mut self, message: String, at: Span, declared: BoundName) {
        let note = format!("`{}` is a `{}`", self.view.token_text(declared.name), self.name(declared.written));
        let error = Diagnostic::error(Code::PatternInvalid, message)
            .with_primary(at, "every pattern of a `case` binds the same names")
            .with_secondary(self.view.token_span(declared.name), note);
        self.body.diagnostics.push(error);
    }

    pub(super) fn pattern_push(&mut self, pattern: Pattern, written: Type) -> u32 {
        self.body.patterns.push(pattern);
        self.body.pattern_types.push(written);
        self.body.patterns.len() as u32 - 1
    }

    /// The row of a pattern inside another, which no `case` of the syntax counts.
    fn nested_pattern_push(&mut self, pattern: Pattern, written: Type) -> u32 {
        self.rows_extra.patterns += 1;
        self.pattern_push(pattern, written)
    }

    /// A guard's conditions and `let` entries, each reading the names of the ones before it, R-276; `None`
    /// once a pattern of it has no row.
    fn guard_check(&mut self, guard: Option<NodeIndex>, mut entries: Vec<Guard>) -> Option<[u32; 2]> {
        let mut refused = false;
        for entry in guard.map(|guard| self.view.children(guard)).unwrap_or_default() {
            if self.view.kind(entry) != NodeKind::LetOperand {
                let condition = self.expression_check(entry, Some(Type::scalar(Scalar::B8)));
                entries.push(Guard::Condition(condition));
                continue;
            }
            let (Some(pattern), Some(value)) = (self.view.slot(entry, 0), self.view.slot(entry, 1)) else { continue };
            let value = self.expression_check(value, None);
            let value_type = self.type_of(value);
            self.scrutinee_matched(value_type);
            let mut names = Names::default();
            let row = self.pattern_read(pattern, value_type, None, &mut names);
            for (name, local) in names.bound() {
                self.name_bind(name, Binding::Local(local));
            }
            match row {
                Some(pattern) => {
                    let pattern = self.nested_pattern_push(pattern, value_type);
                    entries.push(Guard::Let { value, pattern });
                }
                None => refused = true,
            }
        }
        if entries.is_empty() {
            return (!refused).then_some([0, 0]);
        }
        let start = self.body.guards.len() as u32;
        self.body.guards.extend(entries);
        (!refused).then_some([start, self.body.guards.len() as u32])
    }

    /// The error of what is no pattern here; the names inside it still stand for their block, so their uses are not
    /// reported too.
    pub(super) fn pattern_error(
        &mut self,
        node: NodeIndex,
        message: String,
        span: Span,
        label: &str,
        names: &mut Names,
    ) {
        self.error(Code::PatternInvalid, message, span, label);
        self.refused_names_bind(node, names);
    }

    /// Binds the names a refused pattern would, without a type.
    fn refused_names_bind(&mut self, node: NodeIndex, names: &mut Names) {
        match self.view.kind(node) {
            NodeKind::Identifier => {
                if self.view.token_text(node) != "_" && !self.names_matched_constant(node) {
                    self.name_read(node, Type::ERROR, names, Pattern::Bind);
                }
            }
            NodeKind::Tuple | NodeKind::WholePattern => self.refused_names_bind_all(&self.view.children(node), names),
            NodeKind::Call => {
                let callee = self.view.slot(node, 0).map(|callee| self.view.kind(callee));
                if let (Some(NodeKind::EnumLiteral), Some(arguments)) = (callee, self.view.slot(node, 1)) {
                    self.refused_names_bind_all(&self.view.children(arguments), names);
                }
            }
            NodeKind::Literal => {
                let items = self.view.slot(node, 1).map(|items| self.view.children(items)).unwrap_or_default();
                for item in items {
                    self.refused_field_names_bind(item, names);
                }
            }
            _ => {}
        }
    }

    /// Binds what an item of a refused `.{ field, field as name, field = pattern }` does.
    fn refused_field_names_bind(&mut self, item: NodeIndex, names: &mut Names) {
        let bound = match self.view.kind(item) {
            NodeKind::Identifier => Some(item),
            NodeKind::Rename => self.view.slot(item, 1),
            // A plain name after `=` is a constant's, R-212; any other is the new name that `as` gives, N0032.
            NodeKind::Chain => {
                let inside = self.view.children(item).last().copied();
                inside.filter(|&inside| self.view.kind(inside) != NodeKind::Identifier || !self.names_constant(inside))
            }
            _ => None,
        };
        if let Some(bound) = bound {
            self.refused_names_bind(bound, names);
        }
    }

    fn refused_names_bind_all(&mut self, nodes: &[NodeIndex], names: &mut Names) {
        for &node in nodes {
            self.refused_names_bind(node, names);
        }
    }

    /// A name for a value of type `written`: a local of the pattern's own, or the one another pattern of its `case`
    /// gave the name, R-212.
    pub(super) fn name_read(
        &mut self,
        name: NodeIndex,
        written: Type,
        names: &mut Names,
        row: impl FnOnce(u32) -> Pattern,
    ) -> Option<Pattern> {
        let text = self.view.token_text(name);
        let shared =
            names.first.iter().find(|bound| bound.written == written && self.view.token_text(bound.name) == text);
        let local = match shared {
            Some(bound) => bound.local,
            None => self.local_push(written, false),
        };
        self.range_variable_bind(name, local);
        self.seen_at(name).local(self.view.token_span(name), local, written, true);
        names.own.push(BoundName { name, written, local });
        (!written.is_error()).then(|| row(local))
    }

    /// A pattern over a value of type `written`, R-212: `_`, a name that binds the value, a variant, a tuple of
    /// patterns or a constant. `pointed` is the mutability of the pointer a pattern around it looked through, where a
    /// name binds a pointer to its value, or the value itself when that is a pointer. `None` for one a diagnostic
    /// refused.
    pub(super) fn pattern_read(
        &mut self,
        node: NodeIndex,
        written: Type,
        pointed: Option<bool>,
        names: &mut Names,
    ) -> Option<Pattern> {
        let kind = self.view.kind(node);
        if kind == NodeKind::Identifier && self.view.token_text(node) == "_" {
            return Some(Pattern::Any);
        }
        if written.is_error() {
            // The error stands at the type's declaration, and this body lacks the arm.
            self.error_expression();
            self.refused_names_bind(node, names);
            return None;
        }
        if kind == NodeKind::Identifier && !self.names_matched_constant(node) {
            return self.name_pattern(node, written, pointed, names);
        }
        if kind == NodeKind::WholePattern {
            return self.whole_pattern(node, MatchedValue { written, pointed }, names);
        }
        // A type in error reports itself, and a body that matches its variants does not lower.
        if matches!(self.matched(written), Matched::Unknown) {
            self.error_expression();
            self.refused_names_bind(node, names);
            return None;
        }
        if let Some((pointee, mutable)) = written.pointee(self.db) {
            return self.pointee_pattern(node, written, pointee, mutable, names);
        }
        // A text inside another pattern; `string_pattern_read` reads those of a `switch` over one.
        if matches!(self.matched(written), Matched::Text) {
            self.value_waits("P6");
            self.refused_names_bind(node, names);
            return None;
        }
        match kind {
            NodeKind::EnumLiteral => self.variant_pattern(node, None, written, pointed, names),
            NodeKind::Call => self.call_pattern(node, written, pointed, names),
            NodeKind::Tuple => self.tuple_pattern(node, written, pointed, names),
            NodeKind::Number
            | NodeKind::Character
            | NodeKind::Boolean
            | NodeKind::Identifier
            | NodeKind::Member
            | NodeKind::Paren => self.constant_read(node, written, names),
            NodeKind::Chain if self.is_literal(node) => self.constant_read(node, written, names),
            _ => {
                self.value_waits("P6");
                self.refused_names_bind(node, names);
                None
            }
        }
    }

    /// `name @ pattern`: the name binds the value as one alone in its place would, and the pattern matches it.
    fn whole_pattern(&mut self, node: NodeIndex, value: MatchedValue, names: &mut Names) -> Option<Pattern> {
        let MatchedValue { written, pointed } = value;
        let (Some(name), Some(pattern)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else {
            self.error_expression();
            return None;
        };
        // Both are read, so that a refused one leaves the names of the other.
        let name_row = self.name_pattern(name, written, pointed, names);
        let pattern_row = self.pattern_read(pattern, written, pointed, names);
        let (name_row, pattern_row) = (name_row?, pattern_row?);
        let name = self.nested_pattern_push(name_row, written);
        Some(Pattern::Whole { name, pattern: self.nested_pattern_push(pattern_row, written) })
    }

    fn name_pattern(
        &mut self,
        node: NodeIndex,
        written: Type,
        pointed: Option<bool>,
        names: &mut Names,
    ) -> Option<Pattern> {
        let Some(mutable) = pointed else { return self.name_read(node, written, names, Pattern::Bind) };
        if written.is_pointer(self.db) {
            return self.name_read(node, written, names, Pattern::Bind);
        }
        if written.as_scalar() == Some(Scalar::B1) {
            let message = "a `b1` has no address, so no name binds one behind a pointer; match its value, `true` \
                           or `false`";
            self.pattern_error(node, message.to_owned(), self.view.span(node), "a `b1`", names);
            return None;
        }
        self.name_read(node, written.pointer_to(self.db, mutable), names, Pattern::Point)
    }

    /// A pattern over the value `pointer` points to.
    fn pointee_pattern(
        &mut self,
        node: NodeIndex,
        pointer: Type,
        pointee: Type,
        mutable: bool,
        names: &mut Names,
    ) -> Option<Pattern> {
        if pointee.is_pointer(self.db) {
            let message = format!("a pattern looks through one pointer, and `{}` has two", self.name(pointer));
            self.pattern_error(node, message, self.view.span(node), "behind two pointers", names);
            return None;
        }
        let inner = self.pattern_read(node, pointee, Some(mutable), names)?;
        Some(Pattern::Pointee(self.nested_pattern_push(inner, pointee)))
    }

    /// `.name(pattern)`, the one call that is a pattern.
    fn call_pattern(
        &mut self,
        node: NodeIndex,
        written: Type,
        pointed: Option<bool>,
        names: &mut Names,
    ) -> Option<Pattern> {
        let callee = self.view.slot(node, 0).filter(|&callee| self.view.kind(callee) == NodeKind::EnumLiteral);
        let Some(variant) = callee else {
            let message = "a pattern is no call; compare the value in a guard, `case value if value == ...`";
            self.pattern_error(node, message.to_owned(), self.view.span(node), "no pattern", names);
            return None;
        };
        self.variant_pattern(variant, self.view.slot(node, 1), written, pointed, names)
    }

    /// `(pattern, pattern)` over a tuple of as many parts, R-212.
    fn tuple_pattern(
        &mut self,
        node: NodeIndex,
        written: Type,
        pointed: Option<bool>,
        names: &mut Names,
    ) -> Option<Pattern> {
        let nodes = self.view.children(node);
        let Matched::Tuple(types) = self.matched(written) else {
            let message = format!("`{}` is no tuple, which `(pattern, pattern)` takes apart", self.name(written));
            self.pattern_error(node, message, self.view.span(node), "a tuple's pattern", names);
            return None;
        };
        if types.len() != nodes.len() {
            let (held, given) = (types.len(), nodes.len());
            let message = format!("`{}` has {held} parts, and this pattern {given}", self.name(written));
            self.pattern_error(node, message, self.view.span(node), "a tuple's pattern", names);
            return None;
        }
        let mut rows = Vec::with_capacity(nodes.len());
        for (part, &part_type) in nodes.iter().zip(types.iter()) {
            // Each part is read, so that a refused one leaves the names of the others.
            if let Some(pattern) = self.pattern_read(*part, part_type, pointed, names) {
                rows.push(self.nested_pattern_push(pattern, part_type));
            }
        }
        if rows.len() < nodes.len() {
            return None;
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(rows);
        Some(Pattern::Parts([start, self.body.arguments.len() as u32]))
    }

    /// The declaration a name alone names, `None` for a local's.
    pub(super) fn constant_named_alone(&self, node: NodeIndex) -> Option<Declaration> {
        if self.local_find(node).is_some() {
            return None;
        }
        name_find(self.db, self.scope_at(node), self.view.token_text(node)).declaration()
    }

    /// Whether a name is a constant of a number, a truth, a character, an enum or a text, which a pattern matches by value,
    /// R-212, instead of binding the name.
    fn names_matched_constant(&self, node: NodeIndex) -> bool {
        let name = self.view.token_text(node);
        let Found::Declarations(named) = name_find(self.db, self.scope_at(node), name) else { return false };
        if self.local_find(node).is_some() {
            return false;
        }
        match queries::declaration_signature(self.db, named.first()).kind {
            SignatureKind::Integer { .. }
            | SignatureKind::Float { .. }
            | SignatureKind::Boolean(_)
            | SignatureKind::Character(_)
            | SignatureKind::Text { .. } => true,
            SignatureKind::Constant(own) => {
                own.is_character(self.db) || self.is_string(own) || is_counted(own) || self.is_enum_or_in_error(own)
            }
            _ => false,
        }
    }

    fn is_enum_or_in_error(&self, written: Type) -> bool {
        matches!(members_of(self.db, written), Members::Values(_) | Members::Error)
    }

    /// Whether an expression reads a constant that has a type.
    pub(super) fn reads_constant(&self, checked: u32) -> bool {
        let Expression::Read(place) = self.body.expressions[checked as usize] else { return false };
        matches!(self.body.places[place as usize], Place::Named(_))
    }

    /// Whether a name is a declaration's or a compile time parameter's, which no local hides.
    fn names_constant(&self, node: NodeIndex) -> bool {
        if self.local_find(node).is_some() {
            return false;
        }
        let found = name_find(self.db, self.scope_at(node), self.view.token_text(node));
        self.parameter_find(node).is_some() || matches!(found, Found::Declarations(_))
    }

    /// `.name`, which matches whatever the payload, or `.name(pattern)`.
    fn variant_pattern(
        &mut self,
        node: NodeIndex,
        arguments: Option<NodeIndex>,
        written: Type,
        pointed: Option<bool>,
        names: &mut Names,
    ) -> Option<Pattern> {
        let inside = arguments.map(|arguments| self.view.children(arguments)).unwrap_or_default();
        if let Matched::Enum(enumeration) = self.matched(written) {
            let enumeration = EnumType { written, signature: enumeration.signature };
            let pattern = self.enum_value_pattern(node, arguments, enumeration, names);
            if pattern.is_none() {
                self.refused_names_bind_all(&inside, names);
            }
            return pattern;
        }
        let Some((index, payload)) = self.variant_named(node, written) else {
            self.refused_names_bind_all(&inside, names);
            return None;
        };
        let Some(arguments) = arguments else { return Some(Pattern::Variant { index, payload: None }) };
        let (name, _) = self.member_name(node);
        let Some(payload) = payload else {
            let message = format!("`.{name}` carries no payload, so its pattern is `.{name}`");
            self.error(Code::PatternInvalid, message, self.view.span(arguments), "no payload to match");
            self.refused_names_bind_all(&inside, names);
            return None;
        };
        let &[inner] = inside.as_slice() else {
            let message = format!("`.{name}` carries one payload, so its pattern takes one, `.{name}(value)`");
            self.error(Code::PatternInvalid, message, self.view.span(arguments), "one pattern goes here");
            self.refused_names_bind_all(&inside, names);
            return None;
        };
        let pattern = self.pattern_read(inner, payload, pointed, names)?;
        Some(Pattern::Variant { index, payload: Some(self.nested_pattern_push(pattern, payload)) })
    }

    /// The index and the payload of the variant `.name` is of a type, or its error.
    fn variant_named(&mut self, node: NodeIndex, written: Type) -> Option<(u32, Option<Type>)> {
        let matched = self.matched(written);
        // A type a diagnostic reported has no variants to judge by.
        if matches!(matched, Matched::Unknown) {
            return None;
        }
        if is_meta_handle(self.db, written) {
            self.value_waits("P5");
            return None;
        }
        let (name, span) = self.member_name(node);
        let index = variant_index(self.db, written, matched.variants(), name);
        let variant = index.and_then(|index| Some((index as u32, matched.variants().get(index)?.payload)));
        if variant.is_none() {
            let message = format!("`{}` has no variant `{name}`", self.name(written));
            self.error(Code::PatternInvalid, message, span, "no such variant");
        }
        variant
    }

    /// `.name` over an enum, matched by the value it names; `None` once a diagnostic refused it.
    fn enum_value_pattern(
        &mut self,
        node: NodeIndex,
        arguments: Option<NodeIndex>,
        enumeration: EnumType,
        names: &mut Names,
    ) -> Option<Pattern> {
        let name = self.member_name(node).0;
        let Some(value) = enum_value_named(self.db, &enumeration, name) else {
            return self.attached_constant_pattern(node, enumeration.written, names);
        };
        if let Some(arguments) = arguments {
            let message = format!("`.{name}` is a value of an enum and carries no payload");
            self.error(Code::PatternInvalid, message, self.view.span(arguments), "no payload to match");
            return None;
        }
        Some(self.bits_matched(value.bits))
    }

    /// `.name` where the enum names no such value: a constant attached to it, or an error, as a function or a type is.
    fn attached_constant_pattern(&mut self, node: NodeIndex, enumeration: Type, names: &mut Names) -> Option<Pattern> {
        let (name, span) = self.member_name(node);
        if let Some(constant) = self.attached_constant_find(enumeration, name).and_then(|found| found.declaration()) {
            match queries::declaration_signature(self.db, constant).kind {
                SignatureKind::Constant(_) => return self.evaluated_constant_pattern(node, constant, enumeration),
                // None is of the enum's type, which the check of the value reports.
                SignatureKind::Error
                | SignatureKind::Integer { .. }
                | SignatureKind::Float { .. }
                | SignatureKind::Boolean(_)
                | SignatureKind::Text { .. } => return self.constant_read(node, enumeration, names),
                _ => {}
            }
        }
        let message = format!("`{}` has no value `{name}`", self.name(enumeration));
        self.error(Code::PatternInvalid, message, span, "no such value");
        None
    }

    /// The pattern of the one value whose bits are `bits`.
    pub(super) fn bits_matched(&mut self, bits: u128) -> Pattern {
        self.body.integers.push(bits);
        Pattern::Integer(self.body.integers.len() as u32 - 1)
    }

    /// The constant of an enum's, an integer or a boolean type that a path names and whose value its signature does not
    /// hold; `None` for any other, which `constant_read` checks as a value.
    fn evaluated_constant_named(&self, node: NodeIndex) -> Option<Declaration> {
        let (names, walk) = self.path_find(self.unwrapped(node))?;
        if walk.steps.len() < names.len() {
            return None;
        }
        let constant = walk.found.declaration()?;
        let written = queries::declaration_signature(self.db, constant).constant()?;
        (is_counted(written) || self.is_enum_or_in_error(written)).then_some(constant)
    }

    /// A constant whose value the interpreter gives, matched by that value, R-212; `None` once a diagnostic refused it,
    /// one of another type or a second name of a value among them, which a `case` names by its own, R-304.
    fn evaluated_constant_pattern(
        &mut self,
        node: NodeIndex,
        constant: Declaration,
        scrutinee: Type,
    ) -> Option<Pattern> {
        let span = self.view.span(node);
        self.seen_at(node).uses(self.view.last_token_span(node), Target::Declaration(constant));
        let written = queries::declaration_signature(self.db, constant).constant()?;
        let signature = match members_of(self.db, written) {
            // The error stands at the type, and this body is in error with it.
            Members::Error => {
                self.error_expression();
                return None;
            }
            Members::Values(signature) if written == scrutinee => Some(signature),
            _ if written == scrutinee => None,
            _ => {
                let message = format!("expected `{}`, found `{}`", self.name(scrutinee), self.name(written));
                self.error(Code::TypeMismatch, message, span, "another type");
                return None;
            }
        };
        let Some(bits) = constant_bits(self.db, constant) else {
            // The error stands at the constant.
            self.error_expression();
            return None;
        };
        let Some(signature) = signature else {
            let is_boolean = written.as_scalar().is_some_and(Scalar::is_boolean);
            return Some(if is_boolean { Pattern::Boolean(bits != 0) } else { self.bits_matched(bits) });
        };
        let Some(&value) = signature.values.iter().find(|value| value.bits == bits) else {
            // The coverage check counts the values that an open enum names.
            self.value_waits("P6");
            return None;
        };
        if names::member_owner(self.db, constant) == scrutinee.as_named(self.db) {
            let name = format!(".{}", name_text(self.db, value.name));
            let message = format!("`{}` is a second name of `{name}`, and one value has one arm", self.view.text(node));
            let error = Diagnostic::error(Code::PatternInvalid, message)
                .with_primary(span, "a second name")
                .with_help(format!("write `{name}`"))
                .with_edit(Applicability::Certain, span, name);
            self.body.diagnostics.push(error);
            return None;
        }
        Some(self.bits_matched(value.bits))
    }

    /// A literal or a named constant, matched by value, in the scrutinee's type.
    fn constant_read(&mut self, node: NodeIndex, scrutinee: Type, names: &mut Names) -> Option<Pattern> {
        if let Some(constant) = self.evaluated_constant_named(node) {
            return self.evaluated_constant_pattern(node, constant, scrutinee);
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
                if unknown {
                    self.name_read(name, Type::ERROR, names, Pattern::Bind);
                }
                return None;
            }
            Expression::Integer(index) if has_type => Some(Pattern::Integer(index)),
            Expression::Boolean(value) if has_type => Some(Pattern::Boolean(value)),
            Expression::Float(_) if has_type => {
                let message = "no float is a pattern, `-0.0` and NaN making it ambiguous; compare it in a guard, \
                               `case value if value == ...`";
                self.pattern_error(node, message.to_owned(), self.view.span(node), "a float", names);
                return None;
            }
            // A character of a `char`, a struct, waits for the patterns that compare one, R-212.
            _ if has_type
                && scrutinee.is_character(self.db)
                && (self.is_literal(node) || self.reads_constant(checked)) =>
            {
                self.value_waits("P6");
                None
            }
            // Its type or a part of it is the error; without one, as for a pointer to the type, the value is.
            _ if self.body.diagnostics.len() > reported => None,
            _ => {
                let message =
                    "a pattern is a constant; compare any other value in a guard, `case value if value == ...`";
                self.pattern_error(node, message.to_owned(), self.view.span(node), "no constant", names);
                return None;
            }
        };
        if row.is_some() {
            self.expression_take(checked);
        }
        row
    }
}
