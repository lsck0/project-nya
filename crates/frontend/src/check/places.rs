//! Places and structs: a member of a value or an import, and the place an expression names, which it reads, writes or
//! points to, R-047, R-113. The item "structs and places" of P1a is this file's.

use super::names::member_find;
use super::{BodyChecker, Expression, Place, SignatureKind, Statement, Type};
use crate::database::{self as queries, name_text};
use crate::diagnostic::Code;
use crate::query::Target;
use crate::syntax::NodeIndex;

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
        let owner = object_type.as_named(self.db);
        let fields = match owner.map(|declaration| queries::declaration_signature(self.db, declaration)) {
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
                if let Some(owner) = owner {
                    self.seen.uses(span, Target::Field { owner, index: index as u32 });
                }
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

    /// `&place` or `&mut place`, R-047, R-113.
    pub(super) fn address_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `*pointer`, the place it points to.
    pub(super) fn pointee_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `mut` before an operand of a chain where no `&` or type takes it.
    pub(super) fn mutable_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `.{ ... }` or `T.{ ... }`, a struct from its fields' values.
    pub(super) fn struct_literal_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `.name`, a variant of the union its place wants.
    pub(super) fn variant_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `place = value` and the compound assignments, R-116.
    pub(super) fn assign_check(&mut self, _node: NodeIndex) -> Option<Statement> {
        harness::not_supported("P1a")
    }

    /// A checked pointer where a value of its pointee, `expected`, is wanted, R-283.
    pub(super) fn pointee_read(&mut self, _checked: u32, _node: NodeIndex, _expected: Type) {
        harness::not_supported("P1a")
    }
}
