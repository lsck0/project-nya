//! The values a type gives without an initializer, `meta.zero` and `meta.default`, R-117, R-266, and a value seen as
//! its bytes, `meta.bytes`, R-331.

use std::borrow::Cow;
use std::sync::Arc;

use super::generics::{Members, members_of};
use super::types::count_type;
use super::{BodyChecker, Db, Expression, Type, TypeKey, constant_type, type_name};
use crate::database as queries;
use crate::diagnostic::Code;
use crate::lang::{Lanes, Scalar};
use crate::layout::{LayoutKind, TypeLayout, type_layout};
use crate::meta::type_info_constant;
use crate::syntax::NodeIndex;

/// Why a type is refused.
pub(super) struct Refusal {
    /// The type in it that is the cause, or the type itself.
    cause: Type,
    /// What is wrong with that one.
    reason: Cow<'static, str>,
}

impl Refusal {
    pub(super) fn new(cause: Type, reason: impl Into<Cow<'static, str>>) -> Self {
        Self { cause, reason: reason.into() }
    }

    /// The error that `written` `lacks` something, over the type in it that is the cause.
    pub(super) fn message(&self, db: Db<'_>, written: Type, lacks: &str) -> String {
        let (written_name, reason) = (type_name(db, written), &self.reason);
        if written == self.cause {
            return format!("`{written_name}` {lacks}: it {reason}");
        }
        format!("`{written_name}` {lacks}: `{}` in it {reason}", type_name(db, self.cause))
    }
}

/// Whether a type holds itself by value, so that a walk over its parts never ends.
pub(super) fn is_cyclic(db: Db<'_>, written: Type) -> bool {
    // An array holds what its element does, and a scalar holds nothing.
    let held = if let TypeKey::Storage { element, .. } = *written.key(db) { element } else { written };
    held.as_scalar().is_none() && type_layout(db, held).kind == LayoutKind::Cyclic
}

/// Why `written` has no zero, R-117's table, `None` when it has one.
pub(super) fn zero_refusal(db: Db<'_>, written: Type) -> Option<Refusal> {
    let declared = written.as_declared(db).map(|(declaration, _)| declaration);
    if declared.is_some_and(|declaration| queries::shape_requirement(db, declaration).is_some()) {
        return Some(Refusal::new(written, "is a shape, which has no values"));
    }
    if written.niche(db).is_some_and(|niche| niche.bits == 0) {
        return Some(Refusal::new(written, "declares zero as its `@niche`, which is no value of it"));
    }
    match *written.key(db) {
        TypeKey::Pointer { .. } | TypeKey::Function { .. } | TypeKey::CFunction(_) => {
            Some(Refusal::new(written, "is never null"))
        }
        TypeKey::Storage { element, .. } => zero_refusal(db, element),
        TypeKey::Named(_) | TypeKey::Instance { .. } | TypeKey::Tuple(_) | TypeKey::Union(_) => {
            match members_of(db, written) {
                Members::Fields(fields) => fields.iter().find_map(|field| zero_refusal(db, field.field_type)),
                // Any member may be the one that is read.
                Members::Overlaid(members) => members.iter().find_map(|member| zero_refusal(db, member.field_type)),
                Members::Variants(_) if written.is_optional_pointer(db) => None,
                Members::Variants(_) => {
                    Some(Refusal::new(written, "is a union, whose absence or variant is always written"))
                }
                Members::Values(signature) => {
                    let has_zero = signature.open || signature.values.iter().any(|value| value.bits == 0);
                    (!has_zero).then(|| Refusal::new(written, "is an enum that names no value `0`"))
                }
                Members::Error | Members::None => None,
            }
        }
        _ => None,
    }
}

/// Why `written` is not `Plain`, R-331: its bytes are not all values of it, or some have none.
fn plain_refusal(db: Db<'_>, written: Type) -> Option<Refusal> {
    match *written.key(db) {
        TypeKey::Scalar(scalar) | TypeKey::Lanes(Lanes { lane: scalar, .. }) if scalar.is_boolean() => {
            Some(Refusal::new(written, "takes only the patterns of `false` and `true`"))
        }
        _ if written.is_character(db) => Some(Refusal::new(written, "takes only Unicode scalar values")),
        _ if written.niche(db).is_some() => Some(Refusal::new(written, "declares a `@niche`, which is no value of it")),
        TypeKey::Pointer { .. } | TypeKey::Function { .. } | TypeKey::CFunction(_) => {
            Some(Refusal::new(written, "holds an address"))
        }
        TypeKey::Storage { element, .. } => plain_refusal(db, element),
        TypeKey::Named(_) | TypeKey::Instance { .. } | TypeKey::Tuple(_) | TypeKey::Union(_) => {
            match members_of(db, written) {
                Members::Fields(fields) => {
                    if let Some(refusal) = fields.iter().find_map(|field| plain_refusal(db, field.field_type)) {
                        return Some(refusal);
                    }
                    let held: u64 = fields.iter().map(|field| type_layout(db, field.field_type).size).sum();
                    let padding = type_layout(db, written).size.saturating_sub(held);
                    (padding > 0)
                        .then(|| Refusal::new(written, format!("has {padding} bytes of padding, which have no value")))
                }
                Members::Variants(_) => {
                    Some(Refusal::new(written, "is a union, whose tag takes only its variants' numbers"))
                }
                // An open enum takes every pattern of its integer.
                Members::Values(signature) => (!signature.open)
                    .then(|| Refusal::new(written, "is a closed enum, which takes only the integers of its values")),
                Members::Overlaid(_) => {
                    Some(Refusal::new(written, "is a `@c_union`, which does not say which member it holds"))
                }
                Members::Error | Members::None => None,
            }
        }
        _ => None,
    }
}

impl BodyChecker<'_> {
    /// The error of a type that a primitive refuses, at `node`.
    pub(super) fn refuse(&mut self, node: NodeIndex, written: Type, lacks: &str, refusal: Refusal) -> u32 {
        let message = refusal.message(self.db, written, lacks);
        self.error(Code::TypeMismatch, message, self.view.span(node), "this type");
        self.error_expression()
    }

    /// `meta.zero(T)`, R-117.
    pub(super) fn zero_check(&mut self, node: NodeIndex) -> u32 {
        let written = self.type_read(node);
        if written.is_error() || is_cyclic(self.db, written) {
            return self.error_expression();
        }
        if let Some(error) = self.shape_value_error(node, written) {
            self.body.diagnostics.push(error);
            return self.error_expression();
        }
        match zero_refusal(self.db, written) {
            Some(refusal) => self.refuse(node, written, "has no zero", refusal),
            None => self.push(Expression::Zero, written),
        }
    }

    /// `meta.default(T)`, R-117: the declared default of `T`, or without one its zero.
    pub(super) fn default_of_type(&mut self, node: NodeIndex) -> u32 {
        let written = self.type_read(node);
        if written.is_error() {
            return self.error_expression();
        }
        self.default_value(node, written)
    }

    /// The default of `written`, or the error at `node` that it has neither a default nor a zero.
    pub(super) fn default_value(&mut self, node: NodeIndex, written: Type) -> u32 {
        if is_cyclic(self.db, written) {
            return self.error_expression();
        }
        if let Some(error) = self.shape_value_error(node, written) {
            self.body.diagnostics.push(error);
            return self.error_expression();
        }
        let declared = written.as_declared(self.db).map(|(declaration, _)| declaration);
        let is_item = |name| declared.is_some() && declared == queries::language_item(self.db, name);
        if is_item("option") {
            return self
                .push(Expression::Variant { index: self.option_variant(written, false), payload: None }, written);
        }
        if is_item("string") {
            let end = self.body.text.len() as u32;
            return self.push(Expression::Text { start: end, end }, written);
        }
        // The empty slice starts at `meta.dangling`, R-277.
        if is_item("slice") {
            return self.empty_slice(written);
        }
        if let Some(storage) = self.list_storage(written) {
            let TypeKey::Storage { element, count } = *storage.key(self.db) else { panic!("a list fills a storage") };
            if zero_refusal(self.db, element).is_none() && !self.is_default_declared(element) {
                return self.push(Expression::Zero, written);
            }
            let value = self.default_value(node, element);
            if self.type_of(value).is_error() {
                return value;
            }
            self.body.integers.push(u128::from(count.as_value(self.db).unwrap_or(0)));
            let count = self.body.integers.len() as u32 - 1;
            let filled = self.push(Expression::Fill { value, count }, storage);
            return self.struct_push(vec![0, filled], written);
        }
        if let Some(parts) = written.as_tuple(self.db)
            && self.is_default_declared(written)
        {
            let mut pairs = Vec::with_capacity(2 * parts.len());
            for (index, part) in parts.into_iter().enumerate() {
                let value = self.default_value(node, part);
                if self.type_of(value).is_error() {
                    return value;
                }
                pairs.extend([index as u32, value]);
            }
            return self.struct_push(pairs, written);
        }
        if let Members::Fields(fields) = members_of(self.db, written)
            && !fields.is_empty()
            && fields.iter().all(|field| field.has_default)
        {
            let mut pairs = Vec::with_capacity(2 * fields.len());
            for (index, field) in fields.iter().enumerate() {
                let value = self.field_default(node, written, field);
                pairs.extend([index as u32, value]);
            }
            return self.struct_push(pairs, written);
        }
        match zero_refusal(self.db, written) {
            Some(refusal) => self.refuse(node, written, "has neither a declared default nor a zero", refusal),
            None => self.push(Expression::Zero, written),
        }
    }

    /// A slice of no elements, R-277, its first field the pointer nothing reads and its count zero.
    fn empty_slice(&mut self, written: Type) -> u32 {
        let Members::Fields(fields) = members_of(self.db, written) else { return self.error_expression() };
        let mut pairs = Vec::with_capacity(2 * fields.len());
        for (index, field) in fields.iter().enumerate() {
            let is_pointer = field.field_type.pointee(self.db).is_some();
            let row = if is_pointer { Expression::Dangling } else { Expression::Zero };
            let value = self.push(row, field.field_type);
            pairs.extend([index as u32, value]);
        }
        self.struct_push(pairs, written)
    }

    /// Whether a type declares a default, R-237, so that its zero bytes are not it.
    pub(super) fn is_default_declared(&self, written: Type) -> bool {
        let declared = written.as_declared(self.db).map(|(declaration, _)| declaration);
        let is_item = |name| declared.is_some() && declared == queries::language_item(self.db, name);
        if ["option", "string", "slice"].into_iter().any(is_item) {
            return true;
        }
        if let Some(storage) = self.list_storage(written) {
            let TypeKey::Storage { element, .. } = *storage.key(self.db) else { panic!("a list fills a storage") };
            return self.is_default_declared(element);
        }
        // A tuple's default is its parts', one by one, R-117.
        if let Some(parts) = written.as_tuple(self.db) {
            return parts.into_iter().any(|part| self.is_default_declared(part));
        }
        match members_of(self.db, written) {
            Members::Fields(fields) => !fields.is_empty() && fields.iter().all(|field| field.has_default),
            _ => false,
        }
    }

    /// `.{}` where a `?T` is expected, R-117: `.some` of `T`'s default, never `.none`.
    pub(super) fn optional_default(&mut self, node: NodeIndex, written: Type, payload: Type) -> u32 {
        let value = self.default_value(node, payload);
        let index = self.option_variant(written, true);
        self.push(Expression::Variant { index, payload: Some(value) }, written)
    }

    /// The index of an optional's variant with or without a payload.
    pub(super) fn option_variant(&self, written: Type, has_payload: bool) -> u32 {
        let Members::Variants(variants) = members_of(self.db, written) else { return 0 };
        variants.iter().position(|variant| variant.payload.is_some() == has_payload).unwrap_or(0) as u32
    }

    /// `meta.bytes(&value)` and `meta.bytes_mut(&mut value)`, R-331: a slice over the value's own bytes.
    pub(super) fn bytes_check(&mut self, node: NodeIndex, mutable: bool) -> u32 {
        let pointer = self.expression_check(node, None);
        let written = self.type_of(pointer);
        let Some((pointee, writes)) = written.pointee(self.db) else {
            return self.pointer_wanted(written, node);
        };
        if mutable && !writes {
            let message = format!("expected a `*mut` pointer, found `{}`", self.name(written));
            self.error(Code::TypeMismatch, message, self.view.span(node), "reads only");
            return self.error_expression();
        }
        if is_cyclic(self.db, pointee) {
            return self.error_expression();
        }
        if type_layout(self.db, pointee).kind == LayoutKind::TooLarge {
            // A row of the type is what the body's one error of its size finds.
            self.push(Expression::Error, pointee);
            return self.error_expression();
        }
        if let Some(refusal) = plain_refusal(self.db, pointee) {
            return self.refuse(node, pointee, "is not `Plain`, so it has no view as bytes", refusal);
        }
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, mutable);
        let Some(slice) = self.byte_slice(byte_pointer, node) else { return self.error_expression() };
        // The same address as a pointer to bytes.
        let index = self.literal_push(0, Type::scalar(Scalar::U64));
        let start = self.push(Expression::Element { pointer, index }, byte_pointer);
        let count = self.literal_push(u128::from(type_layout(self.db, pointee).size), count_type(self.db));
        self.struct_push(vec![0, start, 1, count], slice)
    }

    /// `Slice` over a pointer to bytes, or `None` and an error at `node` where the prelude marks none.
    pub(super) fn byte_slice(&mut self, byte_pointer: Type, node: NodeIndex) -> Option<Type> {
        let Some(slice) = queries::language_item(self.db, "slice") else {
            let message = "a view of bytes is a `Slice`, and `language/core.nl` marks no `@lang(.slice)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, self.view.span(node), "a view");
            return None;
        };
        Some(Type::declared(self.db, slice, &[byte_pointer]))
    }

    /// `meta.size_of(T)` and `meta.align_of(T)`, R-330.
    pub(super) fn layout_check(&mut self, node: NodeIndex, is_size: bool) -> u32 {
        let written = self.type_read(node);
        if written.is_error() {
            return self.value_unknown(Type::scalar(Scalar::U64));
        }
        let Some(layout) = self.layout_find(written) else { return self.error_expression() };
        let answer = if is_size { layout.size } else { u64::from(layout.align) };
        self.literal_push(u128::from(answer), Type::scalar(Scalar::U64))
    }

    /// The layout of a type a call names, `None` for one without a size, which is an error elsewhere.
    fn layout_find(&mut self, written: Type) -> Option<Arc<TypeLayout>> {
        let layout = type_layout(self.db, written);
        if layout.kind == LayoutKind::TooLarge {
            // A row of the type is what the body's one error of its size finds.
            self.push(Expression::Error, written);
        }
        (!matches!(layout.kind, LayoutKind::Cyclic | LayoutKind::TooLarge)).then_some(layout)
    }

    /// `meta.type_info(T)`, R-225: the address of the constant that describes `T`.
    pub(super) fn type_info_check(&mut self, node: NodeIndex, argument: NodeIndex) -> u32 {
        let described = self.type_read(argument);
        if described.is_error() || self.layout_find(described).is_none() {
            return self.error_expression();
        }
        // The declaration of `meta.type_info` has the error where either is missing.
        let Some(constant) = type_info_constant(self.db, described) else { return self.error_expression() };
        let Some(written) = constant_type(self.db, constant) else { return self.error_expression() };
        let (callee, site) = (self.callee_index(constant), self.view.start(node));
        let place = self.named_place(callee, written, site);
        self.push_at(Expression::Address(place), written.pointer_to(self.db, false), site)
    }

    /// `meta.pointer_cast(P, pointer)`: the same address as the pointer type `P`.
    pub(super) fn pointer_cast_check(&mut self, wanted: NodeIndex, argument: NodeIndex) -> u32 {
        let (wanted_node, wanted) = (wanted, self.type_read(wanted));
        let pointer = self.expression_check(argument, None);
        let written = self.type_of(pointer);
        if written.is_never(self.db) {
            return pointer;
        }
        for (found, node) in [(wanted, wanted_node), (written, argument)] {
            if !found.is_pointer(self.db) {
                return self.pointer_wanted(found, node);
            }
        }
        let index = self.literal_push(0, Type::scalar(Scalar::U64));
        self.push(Expression::Element { pointer, index }, wanted)
    }
}
