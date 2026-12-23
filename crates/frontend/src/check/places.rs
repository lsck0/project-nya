//! Places and structs: a struct or union value built by its literal, R-102, R-118, a member of a value or an import,
//! and the place an expression names, which it reads, writes or points to, R-047, R-113. The item "structs and places"
//! of P1a is this file's.

use super::names::member_find;
use super::{BodyChecker, Expression, Place, SignatureKind, Type};
use crate::database::{self as queries, name_text};
use crate::diagnostic::Code;
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    /// The place an expression names, for a part of it: the place a read is of, or else the value itself.
    fn place_of(&mut self, checked: u32) -> u32 {
        match self.body.expressions[checked as usize] {
            Expression::Read(place) => place,
            _ => self.place_push(Place::Value(checked), self.type_of(checked)),
        }
    }

    pub(super) fn member_check(&mut self, node: NodeIndex) -> u32 {
        let Some(object) = self.view.slot(node, 0) else { return self.error_expression() };
        let (name, span) = self.member_name(node);
        if let Some(target) = self.scope_of(object) {
            let found = member_find(self.db, target, name);
            return self.declaration_value(found, name, node);
        }
        let checked = self.expression_check(object, None);
        let object_type = self.type_of(checked);
        if object_type.is_error() {
            return self.error_expression();
        }
        if object_type.is_pointer(self.db) {
            harness::not_supported("P1a");
        }
        let fields =
            match object_type.as_named(self.db).map(|declaration| queries::declaration_signature(self.db, declaration))
            {
                Some(signature) => match &signature.kind {
                    SignatureKind::Struct(fields) => Some(fields.clone()),
                    SignatureKind::Error => return self.error_expression(),
                    _ => None,
                },
                None => None,
            };
        let Some(fields) = fields else {
            let message = format!("`{}` has no fields", self.name(object_type));
            self.error(Code::FieldUnknown, message, span, "no field");
            return self.error_expression();
        };
        match fields.iter().position(|field| name_text(self.db, field.name) == name) {
            Some(index) => {
                let field_type = fields[index].field_type;
                let object = self.place_of(checked);
                let place = self.place_push(Place::Field { place: object, index: index as u32 }, field_type);
                self.push(Expression::Read(place), field_type)
            }
            None => {
                let message = format!("`{}` has no field `{name}`", self.name(object_type));
                self.error(Code::FieldUnknown, message, span, "no such field");
                self.error_expression()
            }
        }
    }

    /// `.idle`, or `.counted(25)` with its `arguments`, where a union is wanted, R-118: the variant of that name, given
    /// a payload exactly when it carries one.
    pub(super) fn variant_check(
        &mut self,
        name_node: NodeIndex,
        arguments: Option<&[NodeIndex]>,
        expected: Option<Type>,
    ) -> u32 {
        // The fix that writes the type, `T.name`, is R-102's at P3.
        let written = expected.unwrap_or_else(|| harness::not_supported("P3"));
        let (name, span) = self.member_name(name_node);
        let signature =
            written.as_named(self.db).map(|declaration| queries::declaration_signature(self.db, declaration));
        let found = match signature.as_deref().map(|signature| &signature.kind) {
            Some(SignatureKind::Union(variants)) => {
                let index = variants.iter().position(|variant| name_text(self.db, variant.name) == name);
                if index.is_none() {
                    let message = format!("`{}` has no variant `{name}`", self.name(written));
                    self.error(Code::FieldUnknown, message, span, "no such variant");
                }
                index.map(|index| (index as u32, variants[index].payload))
            }
            kind => {
                if !written.is_error() && kind != Some(&SignatureKind::Error) {
                    let message = format!("expected `{}`, found the variant `.{name}`", self.name(written));
                    self.error(Code::TypeMismatch, message, span, "a union's variant");
                }
                None
            }
        };
        match (found, arguments) {
            (Some((index, None)), None) => self.push(Expression::Variant { index, payload: None }, written),
            (Some((index, Some(payload))), Some([argument])) => {
                let checked = self.expression_check(*argument, Some(payload));
                self.push(Expression::Variant { index, payload: Some(checked) }, written)
            }
            (found, arguments) => {
                if let Some((_, payload)) = found {
                    let message = match payload {
                        Some(payload) => format!("the variant `.{name}` takes one `{}`", self.name(payload)),
                        None => format!("the variant `.{name}` takes no payload and is written without `()`"),
                    };
                    self.error(Code::ArgumentsInvalid, message, span, "this variant");
                }
                self.arguments_alone(arguments.unwrap_or_default())
            }
        }
    }

    /// `.{ x = 1, y = 2 }` where a struct is wanted and `T.{ ... }` anywhere, R-102: every field by its name, R-049,
    /// each value of its field's type, in written order, R-326. A mistake in the names gives one error and no value.
    pub(super) fn struct_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let written = match self.view.slot(node, 0) {
            Some(type_node) => self.type_read(type_node),
            // The fix that writes the type, `T.{ ... }`, is R-102's at P3.
            None => expected.unwrap_or_else(|| harness::not_supported("P3")),
        };
        let items = self.view.slot(node, 1).map(|items| self.view.children(items)).unwrap_or_default();
        let signature =
            written.as_named(self.db).map(|declaration| queries::declaration_signature(self.db, declaration));
        let fields = match signature.as_deref().map(|signature| &signature.kind) {
            Some(SignatureKind::Struct(fields)) => fields.as_slice(),
            kind => {
                if !written.is_error() && kind != Some(&SignatureKind::Error) {
                    let message = format!("expected `{}`, found a `.{{ ... }}` literal", self.name(written));
                    self.error(Code::TypeMismatch, message, self.view.span(node), "builds a struct");
                }
                &[]
            }
        };
        let is_struct = matches!(signature.as_deref().map(|signature| &signature.kind), Some(SignatureKind::Struct(_)));
        let mut pairs: Vec<u32> = Vec::with_capacity(2 * items.len());
        let mut given = vec![false; fields.len()];
        let mut names_valid = is_struct;
        for item in items {
            let children = self.view.children(item);
            let named = match children.as_slice() {
                [key, operator, value @ ..]
                    if self.view.kind(item) == NodeKind::Chain
                        && self.view.kind(*key) == NodeKind::Identifier
                        && self.view.token_text(*operator) == "=" =>
                {
                    Some((*key, value))
                }
                _ => None,
            };
            let Some((key, value)) = named else {
                // `x` for `x = x`, R-102, and a positional value, R-118.
                if is_struct {
                    harness::not_supported("P3");
                }
                self.expression_check(item, Some(Type::ERROR));
                continue;
            };
            let name = self.view.token_text(key);
            let index = fields.iter().position(|field| name_text(self.db, field.name) == name);
            let span = self.view.token_span(key);
            match index {
                None if is_struct => {
                    let message = format!("`{}` has no field `{name}`", self.name(written));
                    self.error(Code::FieldUnknown, message, span, "no such field");
                    names_valid = false;
                }
                Some(index) if std::mem::replace(&mut given[index], true) => {
                    self.error(Code::NameTaken, format!("this literal gives `{name}` twice"), span, "given twice");
                    names_valid = false;
                }
                _ => {}
            }
            let field_type = index.map_or(Type::ERROR, |index| fields[index].field_type);
            let checked = self.run_check(value, Some(field_type));
            pairs.extend([index.unwrap_or_default() as u32, checked]);
        }
        if !names_valid {
            return self.error_expression();
        }
        let missing: Vec<String> = fields
            .iter()
            .zip(&given)
            .filter(|(_, given)| !**given)
            .map(|(field, _)| format!("`{}`", name_text(self.db, field.name)))
            .collect();
        if !missing.is_empty() {
            let message = format!(
                "this literal of `{}` leaves out {}; it names every field without a default, R-049",
                self.name(written),
                missing.join(", ")
            );
            self.error(Code::FieldMissing, message, self.view.span(node), "a field is missing");
            return self.error_expression();
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(pairs);
        self.push(Expression::Struct { fields: [start, self.body.arguments.len() as u32] }, written)
    }
}
