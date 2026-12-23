//! Places and structs: a struct or union value built by its literal, R-102, R-118, a member of a value or an import,
//! and the place an expression names, which it reads, writes or points to, R-047, R-113. The item "structs and places"
//! of P1a is this file's.

use std::collections::BTreeMap;

use super::patterns::variant_find;
use super::{BodyChecker, Expression, Place, SignatureKind, Statement, Type};
use crate::database::{self as queries, name_text};
use crate::diagnostic::{Code, FileId, Span};
use crate::query::Target;
use crate::syntax::{Fixity, NodeIndex, NodeKind, number_fault};

/// `=` and R-116's compound assignments, whose list is fixed: any other symbol ending in `=` is an operator.
const ASSIGNMENTS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];

/// Whether the name after a `.` is a number that is no literal of R-262, which the parser reported.
fn is_malformed_number(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_digit()) && number_fault(name.as_bytes()).is_some()
}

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
        if let Some(found) = self.member_named(node) {
            return self.declaration_value(found, name, node);
        }
        let checked = self.expression_check(object, None);
        let written = self.type_of(checked);
        if written.is_error() {
            return self.error_expression();
        }
        if written.is_never(self.db) {
            return checked;
        }
        // `.` reads through one pointer level, R-113.
        let pointee = written.pointee(self.db).map(|(pointee, _)| pointee);
        let object_type = pointee.unwrap_or(written);
        let owner = object_type.as_named(self.db);
        let signature = owner.map(|declaration| queries::declaration_signature(self.db, declaration));
        let fields = match signature.as_ref().map(|signature| &signature.kind) {
            Some(SignatureKind::Struct(fields)) => Some(fields),
            Some(SignatureKind::Error) => return self.error_expression(),
            _ => None,
        };
        let two_pointers = pointee.is_some_and(|pointee| pointee.is_pointer(self.db));
        if is_malformed_number(name) && !two_pointers {
            return self.error_expression();
        }
        let Some(fields) = fields else {
            let message = if two_pointers {
                format!("`.` reads through one pointer, and `{}` has two", self.name(written))
            } else {
                format!("`{}` has no fields", self.name(object_type))
            };
            self.error(Code::FieldUnknown, message, span, "no field");
            return self.error_expression();
        };
        match fields.iter().position(|field| name_text(self.db, field.name) == name) {
            Some(index) => {
                let field_type = fields[index].field_type;
                if let Some(owner) = owner {
                    self.seen.uses(span, Target::Field { owner, index: index as u32 });
                }
                let object = match pointee {
                    Some(pointee) => self.place_push(Place::Pointee(checked), pointee),
                    None => self.place_of(checked),
                };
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

    /// Whether a node of a chain is `=` or a compound assignment.
    pub(super) fn assigns(&self, node: NodeIndex) -> bool {
        self.view.is_infix(node) && ASSIGNMENTS.contains(&self.view.token_text(node))
    }

    /// `place = value`, R-047, the place before the value, R-326; `None` for an expression that assigns nothing.
    pub(super) fn assignment_check(&mut self, node: NodeIndex) -> Option<Statement> {
        if self.view.kind(node) != NodeKind::Chain {
            return None;
        }
        let children = self.view.children(node);
        let at = children.iter().position(|&child| self.assigns(child))?;
        if self.view.token_text(children[at]) != "=" {
            for side in [&children[..at], &children[at + 1..]] {
                self.run_check(side, None);
            }
            return Some(Statement::Expression(self.value_waits("P2")));
        }
        let (target, value) = (&children[..at], &children[at + 1..]);
        let written = self.run_check(target, None);
        let place = self.place_named(written, target);
        let writable = place.is_some_and(|place| self.place_writable(place, self.run_span(target)));
        let never = self.type_of(written).is_never(self.db);
        // A target that never returns gives the value no type to take, and one in error takes any without a word.
        let place_type = match place {
            Some(place) => Some(self.body.place_types[place as usize]),
            None => (!never).then_some(Type::ERROR),
        };
        let value = self.run_check(value, place_type);
        Some(match place {
            Some(place) if writable => Statement::Assign { place, value },
            None if never => {
                self.unreached.push(value);
                Statement::Expression(written)
            }
            _ => Statement::Expression(self.error_expression()),
        })
    }

    /// The bytes of neighbouring nodes of a chain.
    pub(super) fn run_span(&self, nodes: &[NodeIndex]) -> Span {
        match nodes {
            [first, .., last] => Span { end: self.view.span(*last).end, ..self.view.span(*first) },
            _ => nodes.first().map_or(Span::new(FileId(0), 0, 0), |&node| self.view.span(node)),
        }
    }

    /// The local, constant or value a place is a part of, or the pointee it is a part of.
    fn place_root(&self, mut place: u32) -> Place {
        while let Place::Field { place: object, .. } = self.body.places[place as usize] {
            place = object;
        }
        self.body.places[place as usize]
    }

    /// The place `checked`, written as neighbouring nodes of a chain, names, R-113: a local, a pointee, a field of
    /// either, or a constant's bytes. `None` for a `noreturn` value, which ends the path before any place is wanted, and
    /// after the error of what is none of them.
    fn place_named(&mut self, checked: u32, nodes: &[NodeIndex]) -> Option<u32> {
        let written = self.type_of(checked);
        if written.is_error() || written.is_never(self.db) {
            return None;
        }
        let mut named = nodes.first().copied().filter(|_| nodes.len() == 1);
        while let Some(node) = named.filter(|&node| self.view.kind(node) == NodeKind::Paren) {
            named = self.view.slot(node, 0);
        }
        let is_name = named.is_some_and(|node| matches!(self.view.kind(node), NodeKind::Identifier | NodeKind::Member));
        match self.body.expressions[checked as usize] {
            Expression::Read(place) if !matches!(self.place_root(place), Place::Value(_)) => Some(place),
            // An integer a name gives is a constant's.
            Expression::Integer(integer) if is_name => {
                self.unreached.push(checked);
                Some(self.place_push(Place::Constant(integer), written))
            }
            _ => {
                let message = "this is a value and no place: a place is a local, a field or what a pointer points to, \
                               R-113"
                    .to_owned();
                self.error(Code::PlaceInvalid, message, self.run_span(nodes), "no place");
                None
            }
        }
    }

    /// Whether `mut` marks a place, R-047: a `let mut` local, the pointee of a `*mut T`, or a field of either. The error
    /// of one it does not stands at `span`.
    fn place_writable(&mut self, place: u32, span: Span) -> bool {
        let message = match self.place_root(place) {
            Place::Local(local) if self.body.locals[local as usize].mutable => return true,
            Place::Local(_) => "only a local declared `let mut` is written, and a parameter never is".to_owned(),
            Place::Pointee(pointer) => {
                let written = self.type_of(pointer);
                if written.pointee(self.db).is_some_and(|(_, mutable)| mutable) {
                    return true;
                }
                format!("`{}` only reads what it points to; writing takes a `*mut` pointer", self.name(written))
            }
            Place::Constant(_) => "a constant is read-only memory".to_owned(),
            Place::Value(_) | Place::Field { .. } => panic!("a place's root is a local, a pointee or a constant"),
        };
        self.error(Code::PlaceInvalid, message, span, "not marked `mut`");
        false
    }

    /// A chain of prefix operators and their operand: `&place`, `&mut place` and `*pointer`, R-113, which no `std`
    /// declares, R-192.
    pub(super) fn prefix_check(&mut self, nodes: &[NodeIndex]) -> u32 {
        let [operator, operand @ ..] = nodes else { return self.error_expression() };
        if operand.is_empty() {
            return self.operator_alone(*operator);
        }
        let symbol = self.view.token_text(*operator);
        if symbol.bytes().any(|byte| !matches!(byte, b'&' | b'*')) {
            harness::not_supported("P1a");
        }
        self.pointer_operator_check(symbol, *operator, operand)
    }

    /// An operator without an operand, as `x = &;` holds: R-257 reads it as one that takes none, and no declaration of
    /// this phase is one. One that stands before or between operands is missing them, the parser's error.
    pub(super) fn operator_alone(&mut self, operator: NodeIndex) -> u32 {
        let symbol = self.view.token_text(operator);
        if self.view.fixity(operator) == Fixity::Nullary {
            // `..`, every element of what it indexes, is R-298's.
            if symbol.starts_with("..") {
                return self.value_waits("P1b");
            }
            let message = match symbol {
                "&" => "`&` points to the place after it, `&x`, and none stands there".to_owned(),
                "*" => "`*` reads the pointer after it, `*x`, and none stands there".to_owned(),
                _ => format!("no operator `{symbol}` stands without an operand"),
            };
            self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "no operand");
        }
        self.error_expression()
    }

    /// The operators `symbol` spells before `operand`, the outermost first: neighbouring symbols are one token.
    fn pointer_operator_check(&mut self, symbol: &str, operator: NodeIndex, operand: &[NodeIndex]) -> u32 {
        let (outer, inner) = symbol.split_at(1);
        if outer == "*" && inner.starts_with('*') {
            let message = "an expression reads through one pointer; bind the inner one to a `let`".to_owned();
            self.error(Code::PlaceInvalid, message, self.view.token_span(operator), "a second level");
            return self.error_expression();
        }
        let marked = match operand {
            [node] if inner.is_empty() && outer == "&" && self.view.kind(*node) == NodeKind::Mut => {
                self.view.slot(*node, 0)
            }
            _ => None,
        };
        let named = marked.map_or(operand.to_vec(), |place| vec![place]);
        let checked = if inner.is_empty() {
            self.run_check(&named, None)
        } else {
            self.pointer_operator_check(inner, operator, operand)
        };
        if outer == "&" {
            self.address_of(checked, &named, marked.is_some())
        } else {
            self.pointee_of(checked, operator)
        }
    }

    /// The pointer to the place `checked`, written as `nodes`, names.
    fn address_of(&mut self, checked: u32, nodes: &[NodeIndex], mutable: bool) -> u32 {
        if self.type_of(checked).is_never(self.db) {
            return checked;
        }
        let Some(place) = self.place_named(checked, nodes) else { return self.error_expression() };
        if mutable && !self.place_writable(place, self.run_span(nodes)) {
            return self.error_expression();
        }
        if let Place::Local(local) = self.place_root(place) {
            self.body.locals[local as usize].addressed = true;
        }
        let pointer = self.body.place_types[place as usize].pointer_to(self.db, mutable);
        self.push(Expression::Address(place), pointer)
    }

    /// The value the pointer `checked` points to.
    fn pointee_of(&mut self, checked: u32, operator: NodeIndex) -> u32 {
        let written = self.type_of(checked);
        match written.pointee(self.db) {
            Some((pointee, _)) => {
                let place = self.place_push(Place::Pointee(checked), pointee);
                self.push(Expression::Read(place), pointee)
            }
            None if written.is_error() => self.error_expression(),
            None if written.is_never(self.db) => checked,
            None => {
                let message =
                    format!("prefix `*` reads what a pointer points to, and `{}` is none", self.name(written));
                self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "of no pointer");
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
        let Some(written) = expected else {
            self.arguments_alone(arguments.unwrap_or_default(), false);
            return self.value_waits("P3");
        };
        let (name, span) = self.member_name(name_node);
        let signature =
            written.as_named(self.db).map(|declaration| queries::declaration_signature(self.db, declaration));
        let found = match signature.as_deref().map(|signature| &signature.kind) {
            Some(SignatureKind::Union(variants)) => {
                let index = written.as_named(self.db).and_then(|union| variant_find(self.db, union, name));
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
                self.arguments_alone(arguments.unwrap_or_default(), false)
            }
        }
    }

    /// `.{ x = 1, y = 2 }` where a struct is wanted and `T.{ ... }` anywhere, R-102: every field by its name, R-049,
    /// each value of its field's type, in written order, R-326. A mistake in the names gives one error and no value.
    pub(super) fn struct_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let written = match self.view.slot(node, 0) {
            Some(type_node) => self.type_read(type_node),
            // The fix that writes the type, `T.{ ... }`, is R-102's at P3.
            None => match expected {
                Some(expected) => expected,
                None => return self.value_waits("P3"),
            },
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
        // By name, so a literal's check grows with its fields and not with their square; a twice named field is the first.
        let mut indices: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, field) in fields.iter().enumerate() {
            indices.entry(name_text(self.db, field.name)).or_insert(index);
        }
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
                    self.value_waits("P3");
                    names_valid = false;
                }
                self.expression_check(item, Some(Type::ERROR));
                continue;
            };
            let name = self.view.token_text(key);
            let index = indices.get(name).copied();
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
            if let (Some(owner), Some(index)) = (written.as_named(self.db), index) {
                self.seen.uses(span, Target::Field { owner, index: index as u32 });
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
                "this literal of `{}` leaves out {}; it names every field without a default",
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
