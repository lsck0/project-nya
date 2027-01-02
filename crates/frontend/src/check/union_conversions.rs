//! What stands where a union is wanted and has another type. `expression_check` takes a value without a type of its own
//! through steps 1 and 2, as `fold_check` does a negated number; `coerce_at` takes a value that has a type to step 3.
//!
//! 1. `untyped_wrap_plan` says for a value without a type of its own, `3` or `.{ ... }`, which type it is built as and
//!    which `@implicit` variants then go around it. The caller builds it as that type.
//! 2. `wrap_plan_apply` puts those variants around the built value.
//! 3. `union_convert` takes a value that has a type: `value_wrap_in_variant` puts it into the one `@implicit` variant
//!    that carries it, and `union_rebuild` turns a union into another one that has its variants.
//!
//! `UnionConversions` answers beforehand whether a type converts at all, which the choice of an overload asks.
//!
//! The results are ordinary variant and `switch` rows, so the lowering and the interpreter know of none of this.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::characters::character_value;
use super::generics::{Members, members_of};
use super::values::is_cyclic;
use super::{
    Arm, Block, BodyChecker, Db, Expression, INSTANCE_DEPTH_MAX, Pattern, Place, SITE_NONE, SignatureKind, Type,
    TypeKey, VariantSignature,
};
use crate::database::{self as queries, Declaration, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::exact::FoldValue;
use crate::lang::Scalar;
use crate::layout::{LayoutKind, type_layout};
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

// ------------------------------------------------------------------------------------- the variants a value may take

/// A variant that a value of its payload's type becomes without being written, R-120.
#[derive(Clone, Copy)]
pub(super) struct ImplicitVariant {
    pub index: u32,
    pub payload: Type,
}

/// The `@implicit` variants of a declared union, none of any other type; a union written in place marks none.
pub(super) fn implicit_variants(db: Db<'_>, union_type: Type) -> Vec<ImplicitVariant> {
    let Some((declaration, arguments)) = union_type.as_declared(db) else { return Vec::new() };
    let signature = queries::declaration_signature(db, declaration);
    let SignatureKind::Union(variants) = &signature.kind else { return Vec::new() };
    let arguments = arguments.to_vec(db);
    let mut implicit = Vec::new();
    for (index, variant) in variants.iter().enumerate() {
        if let Some(payload) = variant.payload
            && variant.implicit
        {
            implicit.push(ImplicitVariant { index: index as u32, payload: payload.substitute(db, &arguments) });
        }
    }
    implicit
}

/// Whether a type is a union or an instance of one.
pub(super) fn is_union(db: Db<'_>, written: Type) -> bool {
    let Some((declaration, _)) = written.as_declared(db) else { return false };
    matches!(queries::declaration_signature(db, declaration).kind, SignatureKind::Union(_))
}

fn implicit_payload(db: Db<'_>, union_type: Type, variant_index: u32) -> Type {
    let implicit = implicit_variants(db, union_type);
    implicit.iter().find(|variant| variant.index == variant_index).expect("the variant is implicit").payload
}

/// Two `@implicit` variants of one union that would both take a value, by index.
struct AmbiguousVariants {
    union_type: Type,
    first: u32,
    second: u32,
}

// ------------------------------------------------------------------------------------- values without a type of their own

/// A value that takes its type from its place: a `Character` is a literal or a constant without a type.
#[derive(Clone, Copy)]
pub(super) enum UntypedValue<'text> {
    /// A number literal, a constant without a type, or operators over those, which fold.
    Number(FoldRef),
    Character(char),
    Text,
    /// `.{ ... }`.
    StructLiteral(NodeIndex),
    /// `.name`, with a payload or none.
    VariantNamed(&'text str),
}

/// How an untyped value becomes what its place wants.
pub(super) struct WrapPlan {
    /// The type its place wants.
    wanted: Type,
    /// The type it is built as.
    pub built_type: Type,
    /// The `@implicit` variants that go around it, the outermost first.
    variant_indices: Vec<u32>,
}

impl WrapPlan {
    fn without_wrap(built_type: Type) -> Self {
        Self { wanted: built_type, built_type, variant_indices: Vec::new() }
    }
}

/// A search from a union through its `@implicit` variants, and theirs, for the types that accept a value.
struct WrapPlanSearch<'search> {
    wanted: Type,
    accepts: &'search dyn Fn(Type) -> bool,
    /// The variants from the first union to the type being visited.
    variant_indices: Vec<u32>,
    /// The types that led to no plan, and the unions around the one being visited: each is visited once, so a type
    /// that holds itself ends the search and shared payloads do not double it.
    visited: BTreeSet<u32>,
    plans: Vec<WrapPlan>,
}

impl WrapPlanSearch<'_> {
    /// Stops at two plans, which already make the value ambiguous.
    fn plans_collect_from(&mut self, db: Db<'_>, candidate: Type) {
        if self.plans.len() == 2 {
            return;
        }
        if (self.accepts)(candidate) {
            let variant_indices = self.variant_indices.clone();
            self.plans.push(WrapPlan { wanted: self.wanted, built_type: candidate, variant_indices });
            return;
        }
        let is_new = self.visited.insert(candidate.index());
        if !is_new || self.variant_indices.len() == INSTANCE_DEPTH_MAX {
            return;
        }
        let plans_before = self.plans.len();
        for variant in implicit_variants(db, candidate) {
            self.variant_indices.push(variant.index);
            self.plans_collect_from(db, variant.payload);
            self.variant_indices.pop();
        }
        if self.plans.len() > plans_before {
            self.visited.remove(&candidate.index());
        }
    }
}

/// The first two plans that reach a type which `accepts` the value.
pub(super) fn wrap_plans_find(db: Db<'_>, wanted: Type, accepts: &dyn Fn(Type) -> bool) -> Vec<WrapPlan> {
    let mut search =
        WrapPlanSearch { wanted, accepts, variant_indices: Vec::new(), visited: BTreeSet::new(), plans: Vec::new() };
    search.plans_collect_from(db, wanted);
    search.plans
}

/// Where two plans of one value first take different variants.
fn ambiguous_variants_find(db: Db<'_>, first_plan: &WrapPlan, second_plan: &WrapPlan) -> AmbiguousVariants {
    let mut union_type = first_plan.wanted;
    for (&first, &second) in first_plan.variant_indices.iter().zip(&second_plan.variant_indices) {
        if first != second {
            return AmbiguousVariants { union_type, first, second };
        }
        union_type = implicit_payload(db, union_type, first);
    }
    panic!("two plans part, as neither runs on past the type that accepts the value")
}

fn is_number(candidate: Type) -> bool {
    candidate.as_scalar().is_some_and(|scalar| scalar.is_integer() || scalar.is_float())
}

impl<'checker> BodyChecker<'checker> {
    /// The plan for a node that takes its type from its place, R-120.
    pub(super) fn untyped_wrap_plan(&mut self, node: NodeIndex, wanted: Type) -> WrapPlan {
        if implicit_variants(self.db, wanted).is_empty() {
            return WrapPlan::without_wrap(wanted);
        }
        let Some(value) = self.untyped_value_kind(node) else { return WrapPlan::without_wrap(wanted) };
        if let UntypedValue::StructLiteral(literal) = value {
            return self.literal_wrap_plan(literal, wanted);
        }
        self.wrap_plan(value, self.view.span(node), wanted)
    }

    /// The plan for a `.{ ... }` or a `T.{ ... }` built where `wanted` stands or is stated.
    pub(super) fn literal_wrap_plan(&mut self, literal: NodeIndex, wanted: Type) -> WrapPlan {
        if implicit_variants(self.db, wanted).is_empty() {
            return WrapPlan::without_wrap(wanted);
        }
        // `.{}` for a `?T` is `.some` of `T`'s default, R-117, which the literal's own check builds.
        if self.is_option(wanted) && self.literal_items(literal).is_empty() {
            return WrapPlan::without_wrap(wanted);
        }
        self.wrap_plan(UntypedValue::StructLiteral(literal), self.view.span(literal), wanted)
    }

    /// The plan for the number or the character that a tree of a folded chain folds to.
    pub(super) fn number_wrap_plan(&mut self, tree: FoldRef, wanted: Type) -> WrapPlan {
        if implicit_variants(self.db, wanted).is_empty() {
            return WrapPlan::without_wrap(wanted);
        }
        let span = self.fold_span(tree);
        self.wrap_plan(self.folded_value_kind(tree), span, wanted)
    }

    fn folded_value_kind(&self, tree: FoldRef) -> UntypedValue<'checker> {
        if self.integer_written(tree).is_some() {
            return UntypedValue::Number(tree);
        }
        let Ok(FoldValue::Character(character)) = self.untyped_value(tree) else { return UntypedValue::Number(tree) };
        UntypedValue::Character(character)
    }

    /// `None` for a node whose value has a type of its own.
    fn untyped_value_kind(&self, node: NodeIndex) -> Option<UntypedValue<'checker>> {
        match self.view.kind(node) {
            NodeKind::Paren => self.untyped_value_kind(self.view.slot(node, 0)?),
            NodeKind::String => Some(UntypedValue::Text),
            NodeKind::Literal if self.view.slot(node, 0).is_none() => Some(UntypedValue::StructLiteral(node)),
            NodeKind::EnumLiteral => Some(UntypedValue::VariantNamed(self.view.enum_name(node)?)),
            NodeKind::Call if self.takes_its_type(node) => {
                let callee = self.view.slot(node, 0)?;
                Some(UntypedValue::VariantNamed(self.view.enum_name(callee)?))
            }
            _ if self.is_literal(node) => Some(self.folded_value_kind(node.into())),
            _ => None,
        }
    }

    fn is_option(&self, candidate: Type) -> bool {
        let Some((declaration, _)) = candidate.as_declared(self.db) else { return false };
        queries::language_item(self.db, "option") == Some(declaration)
    }

    /// The plan for a value where `wanted` stands. A value nothing in `wanted` takes is built as `wanted`, which
    /// reports it; one that two variants take is reported here.
    fn wrap_plan(&mut self, value: UntypedValue<'_>, span: Span, wanted: Type) -> WrapPlan {
        // The type that holds itself has its error, R-198.
        if is_cyclic(self.db, wanted) {
            return WrapPlan::without_wrap(Type::ERROR);
        }
        let mut plans = self.wrap_plans_for_value(value, wanted);
        if let [first, second] = &plans[..] {
            let ambiguous = ambiguous_variants_find(self.db, first, second);
            self.ambiguous_variants_report("this value", &ambiguous, span);
            return WrapPlan::without_wrap(Type::ERROR);
        }
        plans.pop().unwrap_or(WrapPlan::without_wrap(wanted))
    }

    fn wrap_plans_for_value(&self, value: UntypedValue<'_>, wanted: Type) -> Vec<WrapPlan> {
        // Of several types that hold the literal, its default type is taken: a number's, R-261, or `char`, R-100.
        let default_type = match value {
            UntypedValue::Number(tree) => self.literal_default(tree),
            UntypedValue::Character(_) => self.character_type(),
            UntypedValue::Text | UntypedValue::StructLiteral(_) | UntypedValue::VariantNamed(_) => None,
        };
        if let Some(default_type) = default_type {
            let is_default = |candidate| candidate == default_type && self.type_holds_value(candidate, value);
            let default_plans = wrap_plans_find(self.db, wanted, &is_default);
            if !default_plans.is_empty() {
                return default_plans;
            }
        }
        let holding_plans = wrap_plans_find(self.db, wanted, &|candidate| self.type_holds_value(candidate, value));
        if !holding_plans.is_empty() {
            return holding_plans;
        }
        // `300` for a `?u8` is built as the `u8`, whose error says what is wrong with it.
        let same_kind_plans = wrap_plans_find(self.db, wanted, &|candidate| self.type_has_kind_of(candidate, value));
        if same_kind_plans.len() == 1 { same_kind_plans } else { Vec::new() }
    }

    /// Whether a type takes values of this kind, whatever the value.
    fn type_has_kind_of(&self, candidate: Type, value: UntypedValue<'_>) -> bool {
        match value {
            UntypedValue::Number(_) => is_number(candidate),
            UntypedValue::Character(_) => {
                candidate.is_character(self.db) || candidate.as_scalar().is_some_and(Scalar::is_integer)
            }
            UntypedValue::Text => {
                let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, false);
                let string = queries::language_item(self.db, "string");
                candidate == byte_pointer || string.is_some() && candidate.as_named(self.db) == string
            }
            UntypedValue::StructLiteral(_) => {
                let is_struct = matches!(members_of(self.db, candidate), Members::Fields(_));
                is_struct || candidate.as_lanes(self.db).is_some()
            }
            UntypedValue::VariantNamed(name) => {
                let Members::Variants(variants) = members_of(self.db, candidate) else { return false };
                variants.iter().any(|variant| name_text(self.db, variant.name) == name)
            }
        }
    }

    /// Whether a type takes this very value.
    fn type_holds_value(&self, candidate: Type, value: UntypedValue<'_>) -> bool {
        if !self.type_has_kind_of(candidate, value) {
            return false;
        }
        match value {
            UntypedValue::Number(tree) => candidate.as_scalar().is_some_and(|scalar| self.number_fits(tree, scalar)),
            UntypedValue::Character(character) => character_value(self.db, character, candidate).is_ok(),
            UntypedValue::StructLiteral(literal) => self.struct_takes_literal(candidate, literal),
            UntypedValue::Text | UntypedValue::VariantNamed(_) => true,
        }
    }

    /// Whether a struct has each field that the literal names and a default for each that it leaves out. A list takes a
    /// literal of as many values without names, whose own check follows.
    fn struct_takes_literal(&self, candidate: Type, literal: NodeIndex) -> bool {
        let Members::Fields(fields) = members_of(self.db, candidate) else { return true };
        let items = self.literal_items(literal);
        if items.iter().all(|item| item.name.is_none()) && self.list_takes_count(candidate, items.len()) {
            return true;
        }
        let mut written_names = Vec::with_capacity(items.len());
        for item in &items {
            let Some(name) = self.item_key(item) else { return false };
            written_names.push(self.view.token_text(name));
        }
        let field_names: Vec<&str> = fields.iter().map(|field| name_text(self.db, field.name)).collect();
        if written_names.iter().any(|name| !field_names.contains(name)) {
            return false;
        }
        fields.iter().zip(field_names).all(|(field, name)| field.has_default || written_names.contains(&name))
    }

    /// Whether a type is a list of that many values: an array of the count, or a slice, which takes any.
    fn list_takes_count(&self, candidate: Type, value_count: usize) -> bool {
        if let Some(storage) = self.list_storage(candidate) {
            let TypeKey::Storage { count, .. } = *storage.key(self.db) else { panic!("a list fills a storage") };
            return count.as_value(self.db) == Some(value_count as u64);
        }
        let Some((declaration, _)) = candidate.as_declared(self.db) else { return false };
        queries::language_item(self.db, "slice") == Some(declaration)
    }

    /// Puts the plan's variants around a value built as its type.
    pub(super) fn wrap_plan_apply(&mut self, value: u32, plan: &WrapPlan) {
        if self.type_of(value).is_error() {
            return;
        }
        let mut union_types = Vec::with_capacity(plan.variant_indices.len());
        let mut union_type = plan.wanted;
        for &variant_index in &plan.variant_indices {
            union_types.push(union_type);
            union_type = implicit_payload(self.db, union_type, variant_index);
        }
        for (&index, union_type) in plan.variant_indices.iter().zip(union_types).rev() {
            let payload = self.expression_move_to_end(value);
            self.expression_replace(value, Expression::Variant { index, payload: Some(payload) }, union_type);
        }
    }

    fn ambiguous_variants_report(&mut self, value_text: &str, ambiguous: &AmbiguousVariants, span: Span) {
        let Members::Variants(variants) = members_of(self.db, ambiguous.union_type) else { return };
        let variant_text = |index: u32| {
            let variant = &variants[index as usize];
            let payload = variant.payload.expect("an implicit variant carries a payload");
            format!("`.{}`, a `{}`,", name_text(self.db, variant.name), self.name(payload))
        };
        let message = format!(
            "{value_text} becomes {} or {} two `@implicit` variants of `{}`",
            variant_text(ambiguous.first),
            variant_text(ambiguous.second),
            self.name(ambiguous.union_type)
        );
        let error = Diagnostic::error(Code::OverloadAmbiguous, message)
            .with_primary(span, "either would take it")
            .with_help("write the variant, `.name(value)`");
        self.body.diagnostics.push(error);
    }
}

// ------------------------------------------------------------------------------------- which types convert into which

/// Whether one type converts into another, remembered for a body: a pair is asked for along many paths, and without the
/// table each level of nested unions would double the work.
#[derive(Default)]
pub(super) struct UnionConversions {
    answers: RefCell<BTreeMap<(u32, u32), bool>>,
}

impl UnionConversions {
    /// Whether a value of type `from` stands where `to` is wanted, with or without a conversion, R-279.
    pub fn converts(&self, db: Db<'_>, from: Type, to: Type) -> bool {
        self.converts_within(db, from, to, INSTANCE_DEPTH_MAX)
    }

    /// Whether a value of type `from` stands where `to` is wanted, itself or as what its pointer points to, R-283.
    pub fn converts_or_reads(&self, db: Db<'_>, from: Type, to: Type) -> bool {
        // A pointer behind a pointer is not read and narrowed at once.
        let reads = |pointee: Type| {
            pointee.widens_to(to) || is_union(db, to) && !pointee.narrows_to(db, to) && self.converts(db, pointee, to)
        };
        self.converts(db, from, to) || from.pointee(db).is_some_and(|(pointee, _)| reads(pointee))
    }

    fn converts_within(&self, db: Db<'_>, from: Type, to: Type, depth: usize) -> bool {
        if from == to {
            return true;
        }
        let Some(depth) = depth.checked_sub(1) else { return false };
        let pair = (from.index(), to.index());
        if let Some(&answer) = self.answers.borrow().get(&pair) {
            return answer;
        }
        // A type that holds itself asks for the same pair again: that path adds no way to convert.
        self.answers.borrow_mut().insert(pair, false);
        let wraps = |variant: &ImplicitVariant| self.converts_within(db, from, variant.payload, depth);
        let converts = from.narrows_to(db, to)
            || from.widens_to(to)
            || self.variant_mapping(db, from, to, depth).is_some()
            || implicit_variants(db, to).iter().any(wraps);
        self.answers.borrow_mut().insert(pair, converts);
        converts
    }

    /// When a union converts into another without a wrap: for each variant of `from`, the index of the variant of `to`
    /// that takes its place.
    fn variant_mapping(&self, db: Db<'_>, from: Type, to: Type, depth: usize) -> Option<Vec<u32>> {
        let from_generic = from.as_declared(db).map(|(declaration, _)| declaration);
        let to_generic = to.as_declared(db).map(|(declaration, _)| declaration);
        if from_generic.is_none() || to_generic.is_none() {
            return variant_mapping_by_name(db, from, to);
        }
        // Two unions that a `const` names are types of their own, and as values neither becomes the other, R-213.
        if from_generic != to_generic {
            return None;
        }
        self.variant_mapping_of_instances(db, from, to, depth)
    }

    /// Two instances of one generic convert payload by payload, R-279.
    fn variant_mapping_of_instances(&self, db: Db<'_>, from: Type, to: Type, depth: usize) -> Option<Vec<u32>> {
        let Members::Variants(from_variants) = members_of(db, from) else { return None };
        let Members::Variants(to_variants) = members_of(db, to) else { return None };
        if !arguments_without_payload_equal(db, from, to) {
            return None;
        }
        for (from_variant, to_variant) in from_variants.iter().zip(&to_variants) {
            let (Some(from_payload), Some(to_payload)) = (from_variant.payload, to_variant.payload) else { continue };
            let is_error = is_error_of_result(db, from, from_variant);
            let converts = from_payload.is_never(db)
                || self.converts_within(db, from_payload, to_payload, depth)
                || is_error && variant_mapping_by_name(db, from_payload, to_payload).is_some();
            if !converts {
                return None;
            }
        }
        Some((0..from_variants.len() as u32).collect())
    }
}

/// Whether two instances of one generic agree in every argument that no payload carries: no copy could convert it.
fn arguments_without_payload_equal(db: Db<'_>, from: Type, to: Type) -> bool {
    let Some((generic, from_arguments)) = from.as_declared(db) else { return false };
    let Some((_, to_arguments)) = to.as_declared(db) else { return false };
    let Members::Variants(variants) = members_of(db, Type::declared(db, generic, &[])) else { return false };
    let is_carried = |index: usize| {
        let parameter = Type::parameter(db, index as u32);
        variants.iter().any(|variant| variant.payload.is_some_and(|payload| payload.names(db, parameter)))
    };
    let mut argument_pairs = from_arguments.types(db).zip(to_arguments.types(db)).enumerate();
    argument_pairs.all(|(index, (from_argument, to_argument))| from_argument == to_argument || is_carried(index))
}

/// The mapping into a union that lists every variant of `from` with the same payload: how error unions widen, R-253,
/// where one that a `const` names counts by its variants as well, R-213.
fn variant_mapping_by_name(db: Db<'_>, from: Type, to: Type) -> Option<Vec<u32>> {
    let Members::Variants(from_variants) = members_of(db, from) else { return None };
    let Members::Variants(to_variants) = members_of(db, to) else { return None };
    let mut mapping = Vec::with_capacity(from_variants.len());
    for variant in &from_variants {
        let position =
            to_variants.iter().position(|other| other.name == variant.name && other.payload == variant.payload)?;
        mapping.push(position as u32);
    }
    Some(mapping)
}

pub(super) fn is_error_of_result(db: Db<'_>, holder: Type, variant: &VariantSignature) -> bool {
    let Some((declaration, _)) = holder.as_declared(db) else { return false };
    is_result(db, declaration) && !variant.implicit
}

fn is_result(db: Db<'_>, declaration: Declaration) -> bool {
    queries::language_item(db, "result") == Some(declaration)
}

// ------------------------------------------------------------------------------------- values that have a type

/// What an arm of a built `switch` binds: the local, and the expression that reads it.
#[derive(Clone, Copy)]
pub(super) struct BoundPayload {
    pub local: u32,
    pub read: u32,
}

impl BodyChecker<'_> {
    /// Turns a typed value into the union its place wants; `true` also when it reported why it could not, and `false`
    /// when no conversion exists, which the caller reports. A pointer stands for itself and for the value it points to,
    /// R-283, which a union takes only where no variant carries the pointer.
    pub(super) fn union_convert(&mut self, value: u32, span: Span, wanted: Type) -> bool {
        let value_type = self.type_of(value);
        let read_type = self.pointee_or_self(value_type);
        let implicit = implicit_variants(self.db, wanted);
        // The type that holds itself has its error, R-198.
        if !implicit.is_empty() && is_cyclic(self.db, wanted) {
            return true;
        }
        for exact_type in [value_type, read_type] {
            if implicit.iter().any(|variant| variant.payload == exact_type) {
                let mut exact_variants = implicit;
                exact_variants.retain(|variant| variant.payload == exact_type);
                return self.value_wrap_in_variant(value, span, wanted, &exact_variants);
            }
        }
        let mut converting_variants = implicit;
        converting_variants.retain(|variant| self.conversions.converts_or_reads(self.db, value_type, variant.payload));
        let Some(mapping) = self.conversions.variant_mapping(self.db, read_type, wanted, INSTANCE_DEPTH_MAX) else {
            return self.value_wrap_in_variant(value, span, wanted, &converting_variants);
        };
        if let Some(variant) = converting_variants.first() {
            self.rebuild_or_wrap_report(read_type, variant.index, wanted, span);
            return true;
        }
        if read_type != value_type {
            self.pointee_replace(value, read_type);
        }
        self.union_rebuild(value, span, wanted, &mapping);
        true
    }

    /// Puts a value into the variant that takes it, `false` where none does. Two that do are an error.
    fn value_wrap_in_variant(&mut self, value: u32, span: Span, wanted: Type, taking: &[ImplicitVariant]) -> bool {
        match taking {
            [] => return false,
            [variant] => {
                let payload = self.expression_move_to_end(value);
                self.coerce_at(payload, span, variant.payload);
                let wrapped = Expression::Variant { index: variant.index, payload: Some(payload) };
                self.expression_replace(value, wrapped, wanted);
            }
            [first, second, ..] => {
                let value_text = format!("a `{}`", self.name(self.type_of(value)));
                let ambiguous = AmbiguousVariants { union_type: wanted, first: first.index, second: second.index };
                self.ambiguous_variants_report(&value_text, &ambiguous, span);
            }
        }
        true
    }

    /// Replaces a union by a `switch` over it that builds the variant of `wanted` which the mapping names for each of
    /// its variants, with the payload converted.
    fn union_rebuild(&mut self, value: u32, span: Span, wanted: Type, mapping: &[u32]) {
        let value_type = self.type_of(value);
        let Members::Variants(from_variants) = members_of(self.db, value_type) else { panic!("a union is rebuilt") };
        let Members::Variants(to_variants) = members_of(self.db, wanted) else { panic!("a union is built") };
        let scrutinee = self.expression_move_to_end(value);
        let mut arms = Vec::with_capacity(from_variants.len());
        for ((from_index, from_variant), &to_index) in from_variants.iter().enumerate().zip(mapping) {
            if from_variant.payload.is_some_and(|payload| self.type_has_no_value(payload)) {
                continue;
            }
            let bound = from_variant.payload.map(|payload| self.payload_bind(payload));
            if let Some(bound) = bound
                && let Some(to_payload) = to_variants[to_index as usize].payload
            {
                let is_error = is_error_of_result(self.db, value_type, from_variant);
                self.payload_convert(bound.read, span, to_payload, is_error);
            }
            let payload = bound.map(|bound| bound.read);
            let rebuilt = self.push(Expression::Variant { index: to_index, payload }, wanted);
            arms.push(self.arm_giving_value(value_type, from_index as u32, bound, rebuilt));
        }
        let arms = self.arms_push(arms);
        self.expression_replace(value, Expression::Switch { scrutinee, arms }, wanted);
    }

    /// Converts a payload. The error of a `Result` widens by its variants even where a `const` names both unions,
    /// R-213, which as values would not convert.
    fn payload_convert(&mut self, payload: u32, span: Span, wanted: Type, is_error: bool) {
        let payload_type = self.type_of(payload);
        if is_error
            && payload_type != wanted
            && let Some(mapping) = variant_mapping_by_name(self.db, payload_type, wanted)
        {
            self.union_rebuild(payload, span, wanted, &mapping);
            return;
        }
        self.coerce_at(payload, span, wanted);
    }

    /// The error of a union that could be rebuilt as `wanted` and also be put into one of its variants, which gives
    /// two values, R-120: a `?u8` for a `??u32`.
    fn rebuild_or_wrap_report(&mut self, value_type: Type, wrapping_variant: u32, wanted: Type, span: Span) {
        let Members::Variants(variants) = members_of(self.db, wanted) else { return };
        let wrapping_name = name_text(self.db, variants[wrapping_variant as usize].name);
        let mut kept_names = Vec::new();
        for variant in &variants {
            let name = name_text(self.db, variant.name);
            if name != wrapping_name {
                kept_names.push(format!("`.{name}`"));
            }
        }
        let message = format!(
            "a `{}` becomes a `{}` two ways, which keep {} or put it in `.{wrapping_name}`",
            self.name(value_type),
            self.name(wanted),
            kept_names.join(", ")
        );
        let error = Diagnostic::error(Code::OverloadAmbiguous, message)
            .with_primary(span, "either would take it")
            .with_help(format!("write `.{wrapping_name}(value)`, or a `switch` that builds each variant"));
        self.body.diagnostics.push(error);
    }

    // --------------------------------------------------------------------------------- the rows both kinds build

    /// Copies an expression to a new index, so that one over it can take the index its parent already holds.
    fn expression_move_to_end(&mut self, expression: u32) -> u32 {
        let index = expression as usize;
        let moved = self.push_at(self.body.expressions[index], self.body.types[index], self.body.sites[index]);
        self.body.converted[moved as usize] = self.body.converted[index];
        moved
    }

    /// Makes a checked pointer the value it points to, under the index its parent already holds, for a value that is read
    /// and then widens, R-283, R-031.
    pub(super) fn pointee_replace(&mut self, pointer: u32, pointee: Type) {
        let moved = self.expression_move_to_end(pointer);
        let place = self.place_push(Place::Pointee(moved), pointee);
        self.expression_replace(pointer, Expression::Read(place), pointee);
    }

    pub(super) fn expression_replace(&mut self, expression: u32, replacement: Expression, replacement_type: Type) {
        let index = expression as usize;
        self.body.expressions[index] = replacement;
        self.body.types[index] = replacement_type;
        self.body.converted[index] = replacement_type;
        self.body.sites[index] = SITE_NONE;
    }

    /// Whether no value of the type exists, so no variant over it is ever built, R-215.
    pub(super) fn type_has_no_value(&self, candidate: Type) -> bool {
        type_layout(self.db, candidate).kind == LayoutKind::Never
    }

    /// A local for the payload that an arm takes.
    pub(super) fn payload_bind(&mut self, payload_type: Type) -> BoundPayload {
        let local = self.local_push(payload_type, false);
        let place = self.place_push(Place::Local(local), payload_type);
        BoundPayload { local, read: self.push(Expression::Read(place), payload_type) }
    }

    /// `case .variant(bound): { value };`, over a value of type `matched`.
    pub(super) fn arm_giving_value(
        &mut self,
        matched: Type,
        variant: u32,
        bound: Option<BoundPayload>,
        value: u32,
    ) -> Arm {
        let end = self.body.statements.len() as u32;
        self.arm_over_block(matched, variant, bound, Block { statements: [end, end], value: Some(value) })
    }

    pub(super) fn arm_over_block(
        &mut self,
        matched: Type,
        variant: u32,
        bound: Option<BoundPayload>,
        block: Block,
    ) -> Arm {
        let payload = bound.map(|bound| {
            let payload_type = self.body.locals[bound.local as usize].local_type;
            self.pattern_push(Pattern::Bind(bound.local), payload_type)
        });
        let pattern = self.pattern_push(Pattern::Variant { index: variant, payload }, matched);
        let block_index = self.body.blocks.len() as u32;
        self.body.blocks.push(block);
        Arm { patterns: [pattern, pattern + 1], guards: [0, 0], block: block_index }
    }

    /// The range of the arms in the body's list.
    pub(super) fn arms_push(&mut self, arms: Vec<Arm>) -> [u32; 2] {
        let start = self.body.arms.len() as u32;
        self.body.arms.extend(arms);
        [start, self.body.arms.len() as u32]
    }
}
