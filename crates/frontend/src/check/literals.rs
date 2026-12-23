//! Literals of declared types, `.{ ... }`, `.name` and `.name(value)`, R-049, R-034, and the `meta` primitives, R-247,
//! R-277, R-280.

use std::collections::BTreeMap;

use super::generics::{Members, members_of};
use super::names::Scope;
use super::patterns::variant_find;
use super::{BodyChecker, CheckedBody, Expression, FieldSignature, SITE_NONE, SignatureKind, Type, TypeKey, View};
use crate::database::{self as queries, Declaration, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::expand;
use crate::lang::{Primitive, Scalar, TrapKind};
use crate::precedence::{self, FoldRef, Folded};
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind};

/// An item of a literal: the name it gives, when it gives one, and its value.
struct Item {
    name: Option<NodeIndex>,
    value: FoldRef,
}
const _: () = assert!(size_of::<Item>() == 12);

/// What checking a field's default gave.
pub(super) enum DefaultCheck {
    Checked(u32),
    /// The first error of the default, positioned in the struct's own copy.
    Failed(Option<Diagnostic>),
}

impl BodyChecker<'_> {
    /// Whether a node is a value only its place gives a type: `.{ ... }` without one, `.name` and `.name(value)`.
    pub(super) fn takes_its_type(&self, node: NodeIndex) -> bool {
        match self.view.kind(node) {
            NodeKind::Paren => self.view.slot(node, 0).is_some_and(|inner| self.takes_its_type(inner)),
            NodeKind::EnumLiteral => true,
            NodeKind::Literal => self.view.slot(node, 0).is_none(),
            NodeKind::Call => {
                self.view.slot(node, 0).is_some_and(|callee| self.view.kind(callee) == NodeKind::EnumLiteral)
            }
            _ => false,
        }
    }

    /// `T.{ ... }`, or a node `takes_its_type` holds of, whose type its place gives, R-102.
    pub(super) fn typed_literal_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        match self.view.kind(node) {
            NodeKind::Literal => self.struct_literal(node, expected),
            NodeKind::EnumLiteral => self.variant_check(node, None, expected),
            _ => {
                let Some(callee) = self.view.slot(node, 0) else { return self.error_expression() };
                let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
                self.variant_check(callee, Some(&arguments), expected)
            }
        }
    }

    /// `.{ x = 1, y = 2 }` where a struct is wanted and `T.{ ... }` anywhere, through the struct hook of `std/core`,
    /// R-280.
    fn struct_literal(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let written = match self.view.slot(node, 0) {
            Some(type_node) => self.type_read(type_node),
            // The fix that writes the type, `T.{ ... }`, is R-102's at P3.
            None => match expected {
                Some(expected) => expected,
                None => return self.value_waits("P3"),
            },
        };
        if queries::language_items(self.db).first("literal_struct").is_none() {
            if !super::prelude_broken(self.db) {
                let message = "a literal `.{ ... }` calls the literal hook of its type, and `std/core.nl` marks no \
                               `@lang(.literal_struct)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), self.view.token_span(node), "a literal");
            }
            return self.error_expression();
        }
        self.struct_check(node, written)
    }

    fn literal_items(&self, literal: NodeIndex) -> Vec<Item> {
        let items = self.view.slot(literal, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let read = |node: NodeIndex| {
            let positional = Item { name: None, value: FoldRef::syntax(node) };
            if self.view.kind(node) != NodeKind::Chain {
                return positional;
            }
            let children = self.view.children(node);
            let [key, operator, ..] = children[..] else { return positional };
            if self.view.kind(key) != NodeKind::Identifier || self.view.token_text(operator) != "=" {
                return positional;
            }
            match self.folded.root(node).map(FoldRef::get) {
                Some(Folded::Operator(root)) if self.folded.nodes[root as usize].operator == operator => {
                    Item { name: Some(key), value: self.folded.nodes[root as usize].right }
                }
                // One that did not fold has its error, and its operands are checked with the whole.
                _ => Item { name: Some(key), value: FoldRef::syntax(node) },
            }
        };
        items.into_iter().map(read).collect()
    }

    /// A literal's items as a struct: every field once, by its name, R-049, `x` for `x = x`, R-102, or left to its
    /// default, each value of its field's type, in written order, R-326. A mistake in the names gives no value.
    fn struct_check(&mut self, node: NodeIndex, written: Type) -> u32 {
        let items = self.literal_items(node);
        let fields = match members_of(self.db, written) {
            Members::Fields(fields) => Some(fields),
            Members::Error => None,
            Members::Variants(_) | Members::None => {
                let message = format!("expected `{}`, found a `.{{ ... }}` literal", self.name(written));
                self.error(Code::TypeMismatch, message, self.view.span(node), "builds a struct");
                None
            }
        };
        let Some(fields) = fields else {
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        };
        let shorthand =
            |item: &Item| self.node_named(item.value).filter(|&node| self.view.kind(node) == NodeKind::Identifier);
        if !items.iter().all(|item| item.name.is_some() || shorthand(item).is_some()) {
            // A list goes to a hook the type declares, `Array`'s and `Slice`'s, R-280.
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.value_waits("P5");
        }
        // By name, so a literal's check grows with its fields and not with their square; a twice named field is the
        // first.
        let mut indices: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, field) in fields.iter().enumerate() {
            indices.entry(name_text(self.db, field.name)).or_insert(index);
        }
        let mut pairs: Vec<u32> = Vec::with_capacity(2 * fields.len());
        let mut given = vec![false; fields.len()];
        let mut names_valid = true;
        for item in items {
            let Some(key) = item.name.or_else(|| self.node_named(item.value)) else { continue };
            let (name, span) = (self.view.token_text(key), self.view.token_span(key));
            let index = indices.get(name).copied();
            match index {
                None => {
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
            if let (Some((owner, _)), Some(index)) = (written.as_declared(self.db), index) {
                self.seen_at(key).uses(span, Target::Field { owner, index: index as u32 });
            }
            let field_type = index.map_or(Type::ERROR, |index| fields[index].field_type);
            let checked = self.fold_check(item.value, Some(field_type));
            pairs.extend([index.unwrap_or_default() as u32, checked]);
        }
        if !names_valid {
            return self.error_expression();
        }
        let left_out = || fields.iter().enumerate().filter(|(index, _)| !given[*index]);
        let missing: Vec<String> = left_out()
            .filter(|(_, field)| !field.has_default)
            .map(|(_, field)| format!("`{}`", name_text(self.db, field.name)))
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
        for (index, field) in left_out() {
            let value = self.field_default(node, written, field);
            pairs.extend([index as u32, value]);
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(pairs);
        self.push(Expression::Struct { fields: [start, self.body.arguments.len() as u32] }, written)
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
        let found = match members_of(self.db, written) {
            Members::Variants(variants) => {
                let index = written.as_declared(self.db).and_then(|(union, _)| variant_find(self.db, union, name));
                if index.is_none() {
                    let message = format!("`{}` has no variant `{name}`", self.name(written));
                    self.error(Code::FieldUnknown, message, span, "no such variant");
                }
                index.map(|index| (index as u32, variants[index].payload))
            }
            Members::Error => None,
            Members::Fields(_) | Members::None => {
                let message = format!("expected `{}`, found the variant `.{name}`", self.name(written));
                self.error(Code::TypeMismatch, message, span, "a union's variant");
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

    /// A field's default where a literal leaves it out, evaluated at the literal, R-049. The struct reports its own
    /// default's error, unless it is generic, whose defaults each literal checks.
    fn field_default(&mut self, literal: NodeIndex, written: Type, field: &FieldSignature) -> u32 {
        let Some((declaration, arguments)) = written.as_declared(self.db) else { return self.error_expression() };
        let arguments = &arguments.to_vec(self.db);
        let start = self.body.expressions.len();
        let held = self.body.rows_held();
        let body = std::mem::take(&mut self.body);
        let (body, checked, unreached) = default_check(self.db, declaration, arguments, field, body);
        self.body = body;
        // The default is written in its struct, so this body's syntax counts none of its rows.
        self.rows_extra = self.rows_extra.with(self.body.rows_held(), 1).with(held, -1);
        self.unreached.extend(unreached);
        let site = self.view.start(literal);
        for row in self.body.sites[start..].iter_mut().filter(|row| **row != SITE_NONE) {
            *row = site;
        }
        match checked {
            DefaultCheck::Checked(value) => value,
            DefaultCheck::Failed(diagnostic) => {
                if let Some(diagnostic) = diagnostic.filter(|_| !arguments.is_empty()) {
                    let name = name_text(self.db, field.name);
                    let message =
                        format!("the default of `{name}` in `{}`: {}", self.name(written), diagnostic.message);
                    self.error(diagnostic.code, message, self.view.token_span(literal), "takes the default");
                }
                self.error_expression()
            }
        }
    }

    // ------------------------------------------------------------------------------------------------- primitives

    /// A call of a `meta` primitive, whose arguments and result follow the primitive, not a signature.
    pub(super) fn primitive_call(
        &mut self,
        primitive: Primitive,
        arguments: &[NodeIndex],
        node: NodeIndex,
        span: Span,
    ) -> u32 {
        let takes = match primitive {
            Primitive::Element | Primitive::StorageLiteral | Primitive::Trap => 2,
            Primitive::StorageBit => 2,
            Primitive::StorageBitSet => 3,
            Primitive::StorageStart | Primitive::Dangling => 1,
            // Types and what reads them are values of the interpreter.
            Primitive::Storage | Primitive::Kind | Primitive::Handle => harness::not_supported("P5"),
        };
        if arguments.len() != takes {
            let message = format!("this function takes {takes} arguments, given {}", arguments.len());
            self.error(Code::ArgumentsInvalid, message, span, "called here");
            return self.arguments_alone(arguments, false);
        }
        match (primitive, arguments) {
            (Primitive::Element, [pointer, index]) => {
                let pointer_node = *pointer;
                let pointer = self.expression_check(pointer_node, None);
                let index = self.expression_check(*index, Some(Type::scalar(Scalar::U64)));
                let written = self.type_of(pointer);
                if written.is_never(self.db) {
                    self.unreached.push(index);
                    return pointer;
                }
                if !written.is_pointer(self.db) {
                    return self.pointer_wanted(written, pointer_node);
                }
                self.push(Expression::Element { pointer, index }, written)
            }
            (Primitive::StorageStart, [storage]) => {
                let pointer = self.expression_check(*storage, None);
                let written = self.type_of(pointer);
                if written.is_never(self.db) {
                    return pointer;
                }
                let Some((pointee, mutable)) = written.pointee(self.db) else {
                    return self.pointer_wanted(written, *storage);
                };
                let TypeKey::Storage { element, .. } = *pointee.key(self.db) else {
                    let message = format!("expected a pointer to a `meta.storage`, found `{}`", self.name(written));
                    self.error(Code::TypeMismatch, message, self.view.span(*storage), "no storage");
                    return self.error_expression();
                };
                if element == Type::scalar(Scalar::B1) {
                    let message = format!("`{}` packs its bits, which have no address", self.name(pointee));
                    self.error(Code::PlaceInvalid, message, self.view.span(node), "no start");
                    return self.error_expression();
                }
                let index = self.literal_push(0, Type::scalar(Scalar::U64));
                self.push(Expression::Element { pointer, index }, element.pointer_to(self.db, mutable))
            }
            (Primitive::StorageBit | Primitive::StorageBitSet, [storage, index, value @ ..]) => {
                let bit = Type::scalar(Scalar::B1);
                let pointer = self.expression_check(*storage, None);
                let index = self.expression_check(*index, Some(Type::scalar(Scalar::U64)));
                let written = self.type_of(pointer);
                let pointee = written.pointee(self.db);
                let is_packed = pointee.is_some_and(|(pointee, mutable)| {
                    matches!(*pointee.key(self.db), TypeKey::Storage { element, .. } if element == bit)
                        && (mutable || value.is_empty())
                });
                if !is_packed {
                    if !written.is_error() {
                        let message = format!(
                            "expected a `*{}meta.storage(b1, count)`, found `{}`",
                            if value.is_empty() { "" } else { "mut " },
                            self.name(written)
                        );
                        self.error(Code::TypeMismatch, message, self.view.span(*storage), "no packed storage");
                    }
                    return self.error_expression();
                }
                let site = self.view.start(node);
                let [value] = value else {
                    return self.push_at(Expression::Bit { storage: pointer, index }, bit, site);
                };
                let value = self.expression_check(*value, Some(bit));
                let start = self.body.arguments.len() as u32;
                self.body.arguments.extend([pointer, index, value]);
                let Some(void) = self.void() else { return self.error_expression() };
                self.push_at(Expression::BitSet { arguments: [start, start + 3] }, void, site)
            }
            (Primitive::Dangling, [written]) => {
                let node = *written;
                let written = self.type_read(node);
                if !written.is_pointer(self.db) {
                    return self.pointer_wanted(written, node);
                }
                self.push(Expression::Dangling, written)
            }
            (Primitive::StorageLiteral, [written, literal]) => self.storage_literal(*written, *literal),
            (Primitive::Trap, [kind, message]) => self.trap_check(*kind, *message, node),
            _ => panic!("a primitive's arguments are counted above"),
        }
    }

    fn pointer_wanted(&mut self, written: Type, node: NodeIndex) -> u32 {
        if !written.is_error() {
            let message = format!("expected a pointer, found `{}`", self.name(written));
            self.error(Code::TypeMismatch, message, self.view.span(node), "no pointer");
        }
        self.error_expression()
    }

    /// `meta.storage_literal(T, .{ ... })`, R-280: a struct from its named fields, or a storage from its elements in
    /// order.
    fn storage_literal(&mut self, written: NodeIndex, literal: NodeIndex) -> u32 {
        let type_node = written;
        let written = self.type_read(type_node);
        if self.view.kind(literal) != NodeKind::Literal || self.view.slot(literal, 0).is_some() {
            // The literal a hook was given, R-280, stands in a `meta.Literal`.
            harness::not_supported("P5");
        }
        if written.is_error() {
            return self.error_expression();
        }
        let TypeKey::Storage { element, count } = *written.key(self.db) else {
            return self.struct_check(literal, written);
        };
        let items = self.literal_items(literal);
        if let Some(named) = items.iter().find_map(|item| item.name) {
            let message = "a `meta.storage` takes its elements in order, not by name".to_owned();
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(named), "a name");
            return self.error_expression();
        }
        let count = count.as_value(self.db).unwrap_or(0);
        if items.len() as u64 != count {
            let message = format!("`{}` holds {count} values, given {}", self.name(written), items.len());
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(literal), "another count");
            return self.error_expression();
        }
        let checked: Vec<u32> = items.iter().map(|item| self.fold_check(item.value, Some(element))).collect();
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(checked);
        let elements = [start, self.body.arguments.len() as u32];
        self.push(Expression::Elements { elements }, written)
    }

    /// `meta.trap(.kind, "message")`, R-121, of `noreturn`.
    fn trap_check(&mut self, kind: NodeIndex, message: NodeIndex, node: NodeIndex) -> u32 {
        let Some(name) = self.view.enum_name(kind) else { harness::not_supported("P5") };
        let Some(kind) = TrapKind::from_name(name) else {
            let text = format!("`.{name}` is no kind of trap");
            self.error(Code::FieldUnknown, text, self.view.span(kind), "no such kind");
            return self.error_expression();
        };
        // A message built at run time takes a formatter.
        if self.view.kind(message) != NodeKind::String {
            harness::not_supported("P7");
        }
        let text = self.string_check(message, None);
        let Expression::Text { start, end } = self.body.expressions[text as usize] else {
            return self.error_expression();
        };
        // The row holds the text itself, so nothing evaluates its expression.
        self.unreached.push(text);
        let Some(noreturn) = self.noreturn() else { return self.error_expression() };
        self.push_at(Expression::Trap { kind, start, end }, noreturn, self.view.start(node))
    }
}

/// Checks a field's default in its struct's scope, its compile time parameters bound, into the rows of `body`, and gives
/// those of its expressions that nothing evaluates.
pub(super) fn default_check(
    db: super::Db<'_>,
    declaration: Declaration,
    arguments: &[Type],
    field: &FieldSignature,
    mut body: CheckedBody,
) -> (CheckedBody, DefaultCheck, Vec<u32>) {
    let Some(expanded) = expand::expanded_build(db, declaration) else {
        return (body, DefaultCheck::Failed(None), Vec::new());
    };
    let folded = precedence::chains_fold(&expanded.syntax, &queries::precedence_table(db));
    let view = View::core(&expanded);
    let fields = view
        .declaration()
        .and_then(|node| view.slot(node, 2))
        .and_then(|members| view.slot(members, 2))
        .map(|list| view.children(list))
        .unwrap_or_default();
    let wanted = name_text(db, field.name);
    let node = fields
        .into_iter()
        .find(|&member| view.slot(member, 0).is_some_and(|name| view.token_text(name) == wanted))
        .and_then(|member| view.slot(member, 2));
    let Some(node) = node else {
        return (body, DefaultCheck::Failed(None), Vec::new());
    };
    let outer = std::mem::take(&mut body.diagnostics);
    let mut callee_indices = BTreeMap::new();
    for (index, &callee) in body.callees.iter().enumerate() {
        callee_indices.insert(queries::instance_index(callee), index as u32);
    }
    let mut checker = BodyChecker::new(db, Scope::around(db, declaration), view, &folded, Type::ERROR, Seen::NOTHING);
    checker.parameters.clone_from(&queries::type_parameters(db, declaration).parameters);
    checker.arguments = arguments.to_vec();
    checker.body = body;
    checker.callee_indices = callee_indices;
    let value = checker.expression_check(node, Some(field.field_type));
    let (mut body, unreached) = (checker.body, checker.unreached);
    let failed = std::mem::replace(&mut body.diagnostics, outer);
    let checked = match failed.into_iter().next() {
        Some(diagnostic) => DefaultCheck::Failed(Some(diagnostic)),
        None if body.expressions[value as usize] == Expression::Error => DefaultCheck::Failed(None),
        None => DefaultCheck::Checked(value),
    };
    (body, checked, unreached)
}

/// The errors of a struct's defaults, positioned in its own copy, and the phase one of them waits for.
pub(super) fn defaults_check(db: super::Db<'_>, declaration: Declaration) -> CheckedBody {
    let mut found = CheckedBody::default();
    let signature = queries::declaration_signature(db, declaration);
    let SignatureKind::Struct(fields) = &signature.kind else { return found };
    // A generic struct's are checked by each literal that takes them.
    if !signature.parameters.is_empty() {
        return found;
    }
    for field in fields.iter().filter(|field| field.has_default) {
        let (body, checked, _) = default_check(db, declaration, &[], field, CheckedBody::default());
        found.waits_for = found.waits_for.or(body.waits_for);
        if let DefaultCheck::Failed(diagnostic) = checked {
            found.diagnostics.extend(diagnostic);
        }
    }
    found
}
