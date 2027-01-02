//! Literals of declared types, `.{ ... }`, `.name` and `.name(value)`, R-049, R-034, and the `meta` primitives, R-247,
//! R-277, R-280.

use std::collections::BTreeMap;

use super::contexts::field_type_of;
use super::enums::EnumType;
use super::generics::{Members, members_of};
use super::names::Scope;
use super::operators::has_literal_hook;
use super::patterns::variant_index;
use super::types::count_type;
use super::values::is_cyclic;
use super::{
    BodyChecker, CheckedBody, Expression, FieldSignature, SignatureKind, Type, TypeKey, View, declaration_name_span,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, declaration_file_id, declaration_name, name_text,
};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::expand;
use crate::lang::{Intrinsic, Operation, Primitive, Scalar, TrapKind};
use crate::precedence::{self, FoldRef, Folded};
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind};
use harness::intern::NameId;

/// An item of a literal: the name it gives, when it gives one, and its value.
pub(super) struct Item {
    pub(super) name: Option<NodeIndex>,
    pub(super) value: FoldRef,
}
const _: () = assert!(size_of::<Item>() == 12);

/// What checking a field's default gave.
pub(super) enum DefaultCheck {
    Checked(u32),
    /// The first error of the default, positioned in the struct's own copy.
    Failed(Option<Diagnostic>),
    /// The default needs its own value, or another's that does.
    NeedsItself {
        needs: Vec<DefaultNeed>,
        /// The first other error the default has.
        failed: Option<Diagnostic>,
    },
}

/// A default being checked, and the one around it whose literal takes it.
#[derive(Clone, Copy)]
pub(super) struct OpenDefault<'around> {
    pub(super) declaration: Declaration,
    field: NameId,
    /// The function or constant whose body takes the default, or the struct itself where it checks its own.
    holder: Instance,
    /// Whether the struct is generic, so that only the literals that take its defaults report them.
    generic: bool,
    /// The default around it, and where that one takes this one.
    around: Option<(&'around OpenDefault<'around>, Span)>,
}

/// A step of a cycle of defaults: the field, and where its default takes the next step's.
#[derive(Clone, Copy)]
pub(super) struct DefaultNeed {
    declaration: Declaration,
    field: NameId,
    generic: bool,
    takes: Span,
}

impl View<'_> {
    /// Whether `pattern_names_check` leaves an item of a `.{ }` to the checker, as `ItemPlace::Unresolved` says: one in
    /// an argument, but a variant's, with no function and no block around it there.
    fn is_item_unresolved(&self, item: NodeIndex) -> bool {
        let mut open = vec![(NodeIndex(0), false)];
        while let Some((node, is_unresolved)) = open.pop() {
            if node == item {
                return is_unresolved;
            }
            let callee_token = self.tree.main_token(node).0 as usize;
            let is_template = self.expanded.is_some_and(|expanded| expanded.origins[callee_token].expansion != 0);
            let is_call_of_name = self.kind(node) == NodeKind::Call
                && self.slot(node, 0).is_some_and(|callee| self.kind(callee) != NodeKind::EnumLiteral);
            // The `.next(_)` that a form's template calls is none of the file.
            let is_argument = !is_template && (is_call_of_name || self.kind(node) == NodeKind::Index);
            let ends_patterns = matches!(self.kind(node), NodeKind::Function | NodeKind::Block);
            let is_unresolved = is_argument || is_unresolved && !ends_patterns;
            open.extend(self.children(node).into_iter().map(|child| (child, is_unresolved)));
        }
        false
    }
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

    /// `.{ x = 1, y = 2 }` where a struct is wanted and `T.{ ... }` anywhere, through the struct hook of
    /// `language/core`, R-280.
    fn struct_literal(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let Some(type_node) = self.view.slot(node, 0) else { return self.literal_built(node, expected) };
        // What `: T = .{ ... }` builds, an `@implicit` variant of `T` around it too, R-120.
        let stated = self.type_read(type_node);
        let plan = self.literal_wrap_plan(node, stated);
        let checked = self.literal_built(node, Some(plan.built_type));
        self.wrap_plan_apply(checked, &plan);
        checked
    }

    fn literal_built(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let Some(written) = expected else { return self.literal_untyped(node) };
        if queries::language_item(self.db, "literal_struct").is_none() {
            if !super::prelude_broken(self.db) {
                let message = "a literal `.{ ... }` calls the literal hook of its type, and `language/core.nl` marks \
                               no `@lang(.literal_struct)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), self.view.token_span(node), "a literal");
            }
            return self.error_expression();
        }
        if let Some(error) = self.shape_value_error(node, written) {
            self.body.diagnostics.push(error);
            for item in self.literal_items(node) {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        }
        self.struct_check(node, written)
    }

    /// The error of a value of a shape, which has none, R-223: it names the declaration without its value, since
    /// a forgotten value makes a shape of any struct.
    pub(super) fn shape_value_error(&self, node: NodeIndex, written: Type) -> Option<Diagnostic> {
        let (shape, _) = written.as_declared(self.db)?;
        let requirement = queries::shape_requirement(self.db, shape)?;
        let shape = declaration_name(self.db, shape);
        let message = format!("`{shape}` is a shape, which has no values");
        let error =
            Diagnostic::error(Code::KindWrong, message).with_primary(self.view.span(node), "a value of a shape");
        Some(match declaration_name_span(self.db, requirement) {
            Some(span) => error.with_secondary(span, format!("without a value, so `{shape}` requires it of others")),
            None => error,
        })
    }

    /// The error of a `.{ ... }` where no type is expected, R-102: its fix writes the type before a literal of named
    /// fields, the one declared here whose literal it is, and the tuple `(1, 2)` for a list.
    fn literal_untyped(&mut self, node: NodeIndex) -> u32 {
        let items = self.literal_items(node);
        let names: Option<Vec<&str>> =
            items.iter().map(|item| self.item_key(item).map(|key| self.view.token_text(key))).collect();
        let builds = |members: &Members| {
            let Members::Fields(fields) = members else { return false };
            let Some(names) = &names else { return false };
            names.iter().all(|name| fields.iter().any(|field| name_text(self.db, field.name) == *name))
                && fields.iter().all(|field| field.has_default || names.contains(&name_text(self.db, field.name)))
        };
        let named = if items.is_empty() { None } else { self.type_declared(builds) };
        let span = self.view.span(node);
        let message = "nothing here gives this `.{ ... }` a type".to_owned();
        let error = Diagnostic::error(Code::TypeUnstated, message).with_primary(span, "of no type");
        let is_list = items.len() > 1 && items.iter().all(|item| item.name.is_none());
        self.body.diagnostics.push(match named {
            Some(named) => error.with_help(format!("write its type before it, `{named}.{{ ... }}`")).with_edit(
                Applicability::Suggested,
                Span::new(span.file, span.start, span.start),
                named,
            ),
            None if is_list => {
                let values = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
                let written: Vec<&str> = values.iter().map(|&value| self.view.text(value)).collect();
                let tuple = format!("({})", written.join(", "));
                error.with_help("a tuple holds values without a type written").with_edit(
                    Applicability::Suggested,
                    span,
                    tuple,
                )
            }
            None => {
                error.with_help("write its type before it, `T.{ ... }`, or in the `let`, `let value: T = .{ ... };`")
            }
        });
        for item in items {
            self.fold_check(item.value, Some(Type::ERROR));
        }
        self.error_expression()
    }

    /// The name of the one type without parameters that this file declares and whose members `builds` holds of.
    fn type_declared(&self, builds: impl Fn(&Members) -> bool) -> Option<String> {
        let table = queries::scope_declarations(self.db, self.scope.file);
        let mut found = table.entries.iter().filter(|entry| {
            entry.kind == DeclarationKind::Type
                && queries::type_parameters(self.db, entry.declaration).parameters.is_empty()
                && builds(&members_of(self.db, Type::named(self.db, entry.declaration)))
        });
        let only = found.next()?;
        found.next().is_none().then(|| declaration_name(self.db, only.declaration).to_owned())
    }

    /// Whether a literal of a slice type lists elements, R-280, and gives no fields: `.{ first, second }` does unless
    /// both are names of fields, as in `.{ start, count }`.
    pub(super) fn is_slice_list(&self, written: Type, fields: &[FieldSignature], items: &[Item]) -> bool {
        let Some((declaration, _)) = written.as_declared(self.db) else { return false };
        if queries::language_item(self.db, "slice") != Some(declaration) || items.iter().any(|item| item.name.is_some())
        {
            return false;
        }
        let is_field = |item: &Item| {
            let Some(key) = self.item_key(item) else { return false };
            let name = self.view.token_text(key);
            fields.iter().any(|field| name_text(self.db, field.name) == name)
        };
        !items.iter().all(is_field)
    }

    /// The field an item names, `x` for the bare `x` too, R-102; `None` for a positional value.
    pub(super) fn item_key(&self, item: &Item) -> Option<NodeIndex> {
        let bare = || self.node_named(item.value).filter(|&node| self.view.kind(node) == NodeKind::Identifier);
        item.name.or_else(bare)
    }

    pub(super) fn literal_items(&self, literal: NodeIndex) -> Vec<Item> {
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

    /// `field as name` in a value, which names nothing, R-212.
    pub(super) fn rename_refuse(&mut self, rename: NodeIndex) -> u32 {
        if self.view.is_item_unresolved(rename)
            && let Some(field) = self.view.slot(rename, 0)
        {
            let label = format!("`{}` is a field to build", self.view.token_text(field));
            let error = Diagnostic::error(Code::PatternNameInvalid, "a literal gives no new name")
                .with_primary(self.view.span(rename), label)
                .with_help("write `=` before the field's value");
            self.body.diagnostics.push(error);
        }
        self.error_expression()
    }

    /// `name @ pattern` in a value, which names nothing, R-212.
    pub(super) fn whole_name_refuse(&mut self, whole: NodeIndex) -> u32 {
        if self.view.is_item_unresolved(whole)
            && let Some(name) = self.view.slot(whole, 0)
        {
            let label = format!("`{}` would name the whole value", self.view.token_text(name));
            let error = Diagnostic::error(Code::PatternNameInvalid, "a value gives no name with `@`")
                .with_primary(self.view.span(whole), label)
                .with_help("write the value alone");
            self.body.diagnostics.push(error);
        }
        self.error_expression()
    }

    /// A literal's items as a struct: every field once, by its name, R-049, `x` for `x = x`, R-102, or left to its
    /// default, each value of its field's type, in written order, R-326. A mistake in the names gives no value.
    fn struct_check(&mut self, node: NodeIndex, written: Type) -> u32 {
        let items = self.literal_items(node);
        // `field as name` gives no field a value.
        let nodes = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        if nodes.iter().any(|&item| self.view.kind(item) == NodeKind::Rename) {
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        }
        self.struct_fields_check(node, items, written)
    }

    /// A struct that leaves every field to its default, written as the type's bare name, a tag's, R-073.
    pub(super) fn struct_of_defaults_check(&mut self, node: NodeIndex, written: Type) -> u32 {
        self.struct_fields_check(node, Vec::new(), written)
    }

    fn struct_fields_check(&mut self, node: NodeIndex, items: Vec<Item>, written: Type) -> u32 {
        // A default of a type that holds itself would build one more of it without end.
        if is_cyclic(self.db, written) {
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        }
        if let Some(rest) = self.pattern_rest(&items, written) {
            let error = Diagnostic::error(
                Code::FieldMissing,
                "`..` stands for the fields a pattern leaves out; a literal that builds a value takes none",
            )
            .with_primary(rest, "in a value")
            .with_help("name every field without a default, and leave out those that take theirs");
            self.body.diagnostics.push(error);
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        }
        if let Some(lanes) = written.as_lanes(self.db) {
            return self.lanes_literal(node, &items, lanes);
        }
        if let Some(storage) = self.list_storage(written)
            && items.iter().all(|item| item.name.is_none())
        {
            if items.is_empty() {
                return self.default_value(node, written);
            }
            return match self.elements_check(node, &items, storage, written) {
                Some(elements) => self.struct_push(vec![0, elements], written),
                None => self.error_expression(),
            };
        }
        if items.is_empty()
            && let Some((declaration, arguments)) = written.as_declared(self.db)
        {
            let is_item = |name| queries::language_item(self.db, name) == Some(declaration);
            if is_item("string") || is_item("slice") {
                return self.default_value(node, written);
            }
            if is_item("option")
                && let [payload] = arguments.to_vec(self.db)[..]
            {
                return self.optional_default(node, written, payload);
            }
        }
        let fields = match members_of(self.db, written) {
            Members::Fields(_) if self.is_layout_hidden(written) => {
                let message = self.layout_hidden_text(written);
                self.error(Code::FieldUnknown, message, self.view.span(node), "built here");
                None
            }
            Members::Fields(_) if self.is_any_sealed(written) => {
                let message = "only `meta.any(&value)` builds a `meta.Any`".to_owned();
                self.error(Code::KindWrong, message, self.view.span(node), "built here");
                None
            }
            Members::Fields(fields) => Some(fields),
            Members::Error => None,
            Members::Variants(_) | Members::Overlaid(_) | Members::Values(_) | Members::None => {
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
        if self.is_slice_list(written, &fields, &items) {
            return self.slice_list_check(node, &items, written);
        }
        if let Some(position) = items.iter().position(|item| self.item_key(item).is_none()) {
            let names: Vec<String> =
                fields.iter().map(|field| format!("{} = ...", name_text(self.db, field.name))).collect();
            let message = format!("`{}` is a struct, whose literal names its fields", self.name(written));
            let error = Diagnostic::error(Code::FieldMissing, message)
                .with_primary(self.fold_span(items[position].value), "without a name")
                .with_help(format!("write `.{{ {} }}`", names.join(", ")));
            self.body.diagnostics.push(error);
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return self.error_expression();
        }
        // By name, so a literal's check grows with its fields and not with their square; a twice named field is the
        // first.
        let mut indices: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, field) in fields.iter().enumerate() {
            indices.entry(name_text(self.db, field.name)).or_insert(index);
        }
        // A context made by hand needs every field that `std.Context` declares, of which the first says enough.
        fields.first().into_iter().for_each(|field| self.context_field_reached(field));
        let mut pairs: Vec<u32> = Vec::with_capacity(2 * fields.len());
        let mut given = vec![false; fields.len()];
        let mut names_valid = true;
        let has_niche = written.niche(self.db).is_some();
        for item in items {
            let Some(key) = self.item_key(&item) else { continue };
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
            let field_type = index.map_or(Type::ERROR, |index| field_type_of(self.db, written, &fields, index));
            let mut checked = self.fold_check(item.value, Some(field_type));
            // What holds the niche of a type is its first field.
            if has_niche && index == Some(0) && self.is_literal(item.value) {
                checked = self.niche_literal_refuse(checked, written, self.fold_span(item.value));
            }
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
            let mut value = self.field_default(node, written, field);
            if index == 0 {
                value = self.niche_literal_refuse(value, written, self.view.span(node));
            }
            pairs.extend([index as u32, value]);
        }
        for pair in pairs.as_chunks_mut().0 {
            let [field, value] = pair;
            if *field == 0 {
                *value = self.niche_refuse(*value, written, self.view.start(node));
            }
        }
        self.struct_push(pairs, written)
    }

    /// Where a `..` stands alone among the items of a literal that is no list; in a list it is the full range, R-278.
    fn pattern_rest(&self, items: &[Item], written: Type) -> Option<Span> {
        let declared = written.as_declared(self.db).map(|(declaration, _)| declaration);
        let is_slice = declared.is_some() && declared == queries::language_item(self.db, "slice");
        if (is_slice || self.list_storage(written).is_some()) && items.iter().all(|item| item.name.is_none()) {
            return None;
        }
        let is_rest = |item: &&Item| {
            let Folded::Syntax(chain) = item.value.get() else { return false };
            let is_alone =
                |part: &NodeIndex| self.view.kind(*part) == NodeKind::Operator && self.view.token_text(*part) == "..";
            item.name.is_none()
                && self.view.kind(chain) == NodeKind::Chain
                && matches!(self.view.children(chain)[..], [only] if is_alone(&only))
        };
        items.iter().find(is_rest).map(|item| self.fold_span(item.value))
    }

    /// A struct of `written` from its fields' indices, each beside its value.
    pub(super) fn struct_push(&mut self, pairs: Vec<u32>, written: Type) -> u32 {
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(pairs);
        self.push(Expression::Struct { fields: [start, self.body.arguments.len() as u32] }, written)
    }

    /// The storage a list literal of `written` fills, R-280: the one field of a prelude type that attaches a literal
    /// hook, `Array`'s.
    pub(super) fn list_storage(&self, written: Type) -> Option<Type> {
        // temporary(literal_hook_lists): until P5
        let (declaration, _) = written.as_declared(self.db)?;
        let is_hooked =
            super::prelude(self.db) == Some(declaration.file(self.db)) && has_literal_hook(self.db, declaration);
        match members_of(self.db, written) {
            Members::Fields(fields) if is_hooked => match fields.as_slice() {
                [only] if matches!(only.field_type.key(self.db), TypeKey::Storage { .. }) => Some(only.field_type),
                _ => None,
            },
            _ => None,
        }
    }

    /// The values of the list `literal` as the elements of `storage` in order, whose count they are; `named` is the
    /// type a message calls it by.
    pub(super) fn elements_check(
        &mut self,
        literal: NodeIndex,
        items: &[Item],
        storage: Type,
        named: Type,
    ) -> Option<u32> {
        let TypeKey::Storage { element, count } = *storage.key(self.db) else { panic!("a list fills a storage") };
        let count = count.as_value(self.db).unwrap_or(0);
        if element.as_scalar().is_some() && (items.len() as u64) < count {
            // A vector among an array's values lays its lanes out in it, R-045, so too few values may still fill it.
            return self.elements_short_check(literal, items, element, count, named);
        }
        if items.len() as u64 != count {
            let message = format!("`{}` holds {count} values, given {}", self.name(named), items.len());
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(literal), "another count");
            for item in items {
                self.fold_check(item.value, Some(Type::ERROR));
            }
            return None;
        }
        let checked: Vec<u32> = items.iter().map(|item| self.fold_check(item.value, Some(element))).collect();
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(checked);
        let elements = [start, self.body.arguments.len() as u32];
        Some(self.push(Expression::Elements { elements }, storage))
    }

    /// A list of fewer values than the `count` scalars its array holds: an error, unless its vectors' lanes make up for
    /// them, which waits for the row that lays them out.
    fn elements_short_check(
        &mut self,
        literal: NodeIndex,
        items: &[Item],
        element: Type,
        count: u64,
        named: Type,
    ) -> Option<u32> {
        let reported = self.body.diagnostics.len();
        let mut given = 0;
        let mut has_vector = false;
        let mut is_known = true;
        for item in items {
            let part = self.lanes_part(item.value, element, element);
            let written = self.type_of(part);
            // An untyped value is one number, whatever its fold waits for.
            is_known &= !written.is_error() || self.is_fold_untyped(item.value);
            let lanes = self.lanes_read(written).map(|(_, lanes)| lanes);
            let fitting = lanes.filter(|lanes| Type::scalar(lanes.lane) == element && !lanes.is_matrix());
            match fitting {
                Some(lanes) => {
                    has_vector = true;
                    given += u64::from(lanes.count);
                }
                None => {
                    self.coerce_at(part, self.fold_span(item.value), element);
                    given += 1;
                }
            }
        }
        if !is_known || self.body.diagnostics.len() > reported {
            return None;
        }
        if has_vector && given == count {
            self.value_waits("P3");
            return None;
        }
        let message = format!("`{}` holds {count} values, given {given}", self.name(named));
        self.error(Code::ArgumentsInvalid, message, self.view.token_span(literal), "another count");
        None
    }

    /// `.idle`, or `.counted(25)` with its `arguments`, where a union is wanted, R-118: the variant of that name, given
    /// a payload exactly when it carries one.
    pub(super) fn variant_check(
        &mut self,
        name_node: NodeIndex,
        arguments: Option<&[NodeIndex]>,
        expected: Option<Type>,
    ) -> u32 {
        let (name, span) = self.member_name(name_node);
        let Some(written) = expected else {
            let has_variant = |members: &Members| match members {
                Members::Variants(variants) => variants.iter().any(|row| name_text(self.db, row.name) == name),
                Members::Values(signature) => signature.values.iter().any(|row| name_text(self.db, row.name) == name),
                _ => false,
            };
            let whole = self.view.span(name_node);
            let error = Diagnostic::error(Code::TypeUnstated, format!("nothing here gives `.{name}` a type"))
                .with_primary(whole, "of no type");
            self.body.diagnostics.push(match self.type_declared(has_variant) {
                Some(named) => error.with_help(format!("write its type before it, `{named}.{name}`")).with_edit(
                    Applicability::Suggested,
                    Span::new(whole.file, whole.start, whole.start),
                    named,
                ),
                None => error.with_help(format!("write its type before it, `T.{name}`")),
            });
            return self.arguments_alone(arguments.unwrap_or_default(), false);
        };
        let members = members_of(self.db, written);
        if let Members::Values(signature) = members {
            let Some(arguments) = arguments else {
                return self.enum_literal_check(name_node, &EnumType { written, signature });
            };
            self.enum_payload_refuse(written, name, span);
            return self.arguments_alone(arguments, false);
        }
        let found = match members {
            Members::Variants(variants) => {
                let index = variant_index(self.db, written, &variants, name);
                if index.is_none() {
                    let message = format!("`{}` has no variant `{name}`", self.name(written));
                    self.error(Code::FieldUnknown, message, span, "no such variant");
                }
                index.map(|index| (index as u32, variants[index].payload))
            }
            Members::Error => None,
            Members::Fields(_) | Members::Overlaid(_) | Members::Values(_) | Members::None => {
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
    pub(super) fn field_default(&mut self, literal: NodeIndex, written: Type, field: &FieldSignature) -> u32 {
        // A tagged field of the context starts from its own struct's defaults, R-200.
        if field.is_tagged() {
            return self.default_value(literal, field.field_type);
        }
        let Some((declaration, arguments)) = written.as_declared(self.db) else { return self.error_expression() };
        let takes = self.view.token_span(literal);
        if let Some(needs) = self.default_open.and_then(|open| open.needs_until(declaration, field.name, takes)) {
            self.default_needs.get_or_insert(needs);
            return self.error_expression();
        }
        let arguments = &arguments.to_vec(self.db);
        let around = self.default_open.map(|open| (open, takes));
        let open =
            OpenDefault { declaration, field: field.name, holder: self.holder, generic: !arguments.is_empty(), around };
        let expressions_before = self.body.expressions.len();
        let list_constants_before = self.body.list_constants.len();
        let held = self.body.rows_held();
        let body = std::mem::take(&mut self.body);
        let (body, checked, unreached) = default_check(self.db, &open, arguments, field, body);
        self.body = body;
        // The default is written in its struct, so this body's syntax counts none of its rows.
        self.rows_extra = self.rows_extra.with(self.body.rows_held(), 1).with(held, -1);
        self.unreached.extend(unreached);
        let site = self.view.start(literal);
        self.body.sites_replace(expressions_before, list_constants_before, site);
        match checked {
            DefaultCheck::Checked(value) => value,
            DefaultCheck::Failed(failed) => {
                self.default_error(literal, written, field, failed.filter(|_| !arguments.is_empty()));
                self.error_expression()
            }
            DefaultCheck::NeedsItself { needs, failed } => {
                self.default_error(literal, written, field, failed.filter(|_| !arguments.is_empty()));
                if self.default_open.is_some() {
                    self.default_needs.get_or_insert(needs);
                } else if needs.iter().all(|need| need.generic) {
                    let message = needs_message(self.db, &needs);
                    self.error(Code::NeedsItself, message, self.view.token_span(literal), "takes the default");
                }
                self.error_expression()
            }
        }
    }

    /// The error of a generic struct's default, at the literal that takes it; any other struct's own check reports it.
    fn default_error(&mut self, literal: NodeIndex, written: Type, field: &FieldSignature, failed: Option<Diagnostic>) {
        let Some(failed) = failed else { return };
        let name = name_text(self.db, field.name);
        let message = format!("the default of `{name}` in `{}`: {}", self.name(written), failed.message);
        self.error(failed.code, message, self.view.token_span(literal), "takes the default");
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
            Primitive::Element
            | Primitive::StorageLiteral
            | Primitive::Trap
            | Primitive::TagFind
            | Primitive::CUnionRead => 2,
            Primitive::StorageBit | Primitive::PointerCast => 2,
            Primitive::StorageBitSet => 3,
            Primitive::Require => {
                let message = "`meta.require` is an entry of a `requires` clause, and stands nowhere else";
                self.error(Code::KindWrong, message.to_owned(), span, "in a body");
                return self.error_expression();
            }
            Primitive::StorageStart
            | Primitive::Address
            | Primitive::TypeInfo
            | Primitive::Tagged
            | Primitive::Dangling
            | Primitive::Zero
            | Primitive::Default
            | Primitive::Bytes
            | Primitive::BytesMut
            | Primitive::SizeOf
            | Primitive::AlignOf
            | Primitive::Embed
            | Primitive::Spirv
            | Primitive::EnumValue
            | Primitive::CountOf
            | Primitive::Values => 1,
            // Types and what reads them are values of the interpreter.
            Primitive::Storage
            | Primitive::CFunction
            | Primitive::CType
            | Primitive::Kind
            | Primitive::Handle
            | Primitive::Count => harness::not_supported("P5"),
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
            (Primitive::Address, [pointer]) => self.address_check(node, *pointer),
            (Primitive::TypeInfo, [written]) => self.type_info_check(node, *written),
            (Primitive::Tagged, [tag]) => self.tagged_check(node, *tag),
            (Primitive::PointerCast, [written, pointer]) => self.pointer_cast_check(*written, *pointer),
            (Primitive::Dangling, [written]) => {
                let node = *written;
                let written = self.type_read(node);
                if !written.is_pointer(self.db) {
                    return self.pointer_wanted(written, node);
                }
                self.push(Expression::Dangling, written)
            }
            (Primitive::Zero, [written]) => self.zero_check(*written),
            (Primitive::Default, [written]) => self.default_of_type(*written),
            (Primitive::Bytes, [pointer]) => self.bytes_check(*pointer, false),
            (Primitive::BytesMut, [pointer]) => self.bytes_check(*pointer, true),
            (Primitive::SizeOf, [written]) => self.layout_check(*written, true),
            (Primitive::AlignOf, [written]) => self.layout_check(*written, false),
            (Primitive::EnumValue, [value]) => self.enum_integer_check(*value),
            (Primitive::Values, [written]) => self.enum_values_check(*written),
            (Primitive::StorageLiteral, [written, literal]) => self.storage_literal(*written, *literal),
            (Primitive::TagFind, [target, tag]) => self.tag_find_call_check(*target, *tag),
            (Primitive::Embed, [path]) => self.embed_check(node, *path),
            (Primitive::Spirv, [entry]) => self.spirv_check(*entry),
            (Primitive::CUnionRead, [written, value]) => self.c_union_read_check(node, *written, *value),
            (Primitive::CountOf, [value]) => self.count_check(*value),
            (Primitive::Trap, [kind, message]) => self.trap_check(*kind, *message, node),
            _ => panic!("a primitive's arguments are counted above"),
        }
    }

    /// `meta.address(pointer)`, R-327: the integer of a pointer's bits, which only run time has.
    fn address_check(&mut self, node: NodeIndex, argument: NodeIndex) -> u32 {
        let pointer = self.expression_check(argument, None);
        let written = self.type_of(pointer);
        if written.is_never(self.db) {
            return pointer;
        }
        if !written.is_pointer(self.db) {
            return self.pointer_wanted(written, argument);
        }
        self.push_at(Expression::Recast(pointer), Type::scalar(Scalar::U64), self.view.start(node))
    }

    /// `meta.count_of(value)`: the value itself where a count is a `u64`, else converted, which traps with `overflow`.
    fn count_check(&mut self, value: NodeIndex) -> u32 {
        let wide = Type::scalar(Scalar::U64);
        let count = count_type(self.db);
        let checked = self.expression_check(value, Some(wide));
        if count == wide || self.type_of(checked).is_never(self.db) {
            return checked;
        }
        let target = count.as_scalar().expect("a count is an integer");
        let intrinsic = Intrinsic { operand: Scalar::U64, operation: Operation::Convert, target };
        self.lanes_intrinsic(intrinsic, &[checked], count, self.view.start(value))
    }

    pub(super) fn pointer_wanted(&mut self, written: Type, node: NodeIndex) -> u32 {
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
        if !matches!(written.key(self.db), TypeKey::Storage { .. }) {
            return self.struct_check(literal, written);
        }
        let items = self.literal_items(literal);
        if let Some(named) = items.iter().find_map(|item| item.name) {
            let message = "a `meta.storage` takes its elements in order, not by name".to_owned();
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(named), "a name");
            return self.error_expression();
        }
        self.elements_check(literal, &items, written, written).unwrap_or_else(|| self.error_expression())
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

/// The value that a literal's syntax gives the field `name`.
pub(super) fn literal_field(view: &View<'_>, literal: NodeIndex, name: &str) -> Option<NodeIndex> {
    let items = view.slot(literal, 1).map(|list| view.tree.children(list))?;
    items.filter(|&item| view.kind(item) == NodeKind::Chain).find_map(|item| {
        let mut parts = view.tree.children(item);
        let (key, operator, value) = (parts.next()?, parts.next()?, parts.next()?);
        let is_wanted = view.token_text(key) == name && view.token_text(operator) == "=";
        (is_wanted && parts.next().is_none()).then_some(value)
    })
}

/// Checks a field's default in its struct's scope, its compile time parameters bound, into the rows of `body`, and gives
/// those of its expressions that nothing evaluates.
pub(super) fn default_check(
    db: super::Db<'_>,
    open: &OpenDefault<'_>,
    arguments: &[Type],
    field: &FieldSignature,
    mut body: CheckedBody,
) -> (CheckedBody, DefaultCheck, Vec<u32>) {
    let declaration = open.declaration;
    let Some(expanded) = expand::expanded_build(db, declaration) else {
        return (body, DefaultCheck::Failed(None), Vec::new());
    };
    let folded = precedence::copy_chains_fold(db, &expanded.syntax);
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
        .filter_map(|member| view.unmarked(member))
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
    let scope = Scope::around(db, declaration);
    let mut checker = BodyChecker::new(db, open.holder, scope, view, &folded, Type::ERROR, Seen::NOTHING);
    checker.parameters.clone_from(&queries::type_parameters(db, declaration).parameters);
    checker.arguments = arguments.to_vec();
    checker.body = body;
    checker.callee_indices = callee_indices;
    checker.default_open = Some(open);
    let value = checker.expression_check(node, Some(field.field_type));
    let needs = checker.default_needs;
    let (mut body, unreached) = (checker.body, checker.unreached);
    let failed = std::mem::replace(&mut body.diagnostics, outer);
    let failed = failed.into_iter().next();
    if let Some(needs) = needs {
        return (body, DefaultCheck::NeedsItself { needs, failed }, unreached);
    }
    let checked = match failed {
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
    for field in fields.iter().filter(|field| field.has_default && field.of_context.is_none()) {
        let holder = Instance::of(db, declaration);
        let open = OpenDefault { declaration, field: field.name, holder, generic: false, around: None };
        let (body, checked, _) = default_check(db, &open, &[], field, CheckedBody::default());
        found.waits_for = found.waits_for.or(body.waits_for);
        match checked {
            DefaultCheck::Failed(diagnostic) => found.diagnostics.extend(diagnostic),
            DefaultCheck::NeedsItself { needs, failed } => {
                found.diagnostics.extend(failed);
                found.diagnostics.extend(needs_diagnostic(db, &open, needs));
            }
            DefaultCheck::Checked(_) => {}
        }
    }
    found
}

impl OpenDefault<'_> {
    /// The steps from the open default of `field` to this one, whose literal at `takes` takes that field's default,
    /// `None` when it is not open. The compile time arguments are left out: one default is written for all of them, so
    /// one that takes itself over others never ends either.
    fn needs_until(&self, declaration: Declaration, field: NameId, takes: Span) -> Option<Vec<DefaultNeed>> {
        let mut needs = Vec::new();
        let (mut step, mut takes) = (self, takes);
        loop {
            needs.push(DefaultNeed { declaration: step.declaration, field: step.field, generic: step.generic, takes });
            if (step.declaration, step.field) == (declaration, field) {
                needs.reverse();
                return Some(needs);
            }
            (step, takes) = step.around?;
        }
    }
}

/// Each step's need of the next around a cycle of defaults, `First.left` needs `Second.right`.
fn needs_texts(db: super::Db<'_>, needs: &[DefaultNeed]) -> Vec<String> {
    let name =
        |need: &DefaultNeed| format!("`{}.{}`", declaration_name(db, need.declaration), name_text(db, need.field));
    let next = needs.iter().cycle().skip(1);
    needs.iter().zip(next).map(|(need, next)| format!("{} needs {}", name(need), name(next))).collect()
}

fn needs_message(db: super::Db<'_>, needs: &[DefaultNeed]) -> String {
    let (declaration, field) = (needs[0].declaration, needs[0].field);
    let (owner, steps) = (declaration_name(db, declaration), needs_texts(db, needs).join(", "));
    format!("`{owner}.{}` needs itself to be computed: {steps}", name_text(db, field))
}

/// The error of a cycle of defaults, R-198, when the default at `open` reports it: the one with the smallest key among
/// the steps whose struct is not generic. Each step finds the same cycle, since each follows the first literal in it
/// that leads to one.
fn needs_diagnostic(db: super::Db<'_>, open: &OpenDefault<'_>, mut needs: Vec<DefaultNeed>) -> Option<Diagnostic> {
    let key = |&step: &usize| {
        let (declaration, field) = (needs[step].declaration, needs[step].field);
        let name = declaration_name(db, declaration);
        let path = declaration.file(db).path(db);
        (path, name, declaration.signature(db), declaration.ordinal(db), name_text(db, field))
    };
    let first = (0..needs.len()).filter(|&step| !needs[step].generic).min_by_key(key)?;
    if (needs[first].declaration, needs[first].field) != (open.declaration, open.field) {
        return None;
    }
    needs.rotate_left(first);
    let mut error = Diagnostic::error(Code::NeedsItself, needs_message(db, &needs));
    for (step, (need, text)) in needs.iter().zip(needs_texts(db, &needs)).enumerate() {
        // The first step's literal stands in the copy the diagnostic is reported for.
        error = match step {
            0 => error.with_primary(need.takes, format!("{text} here")),
            _ => {
                let span = Span { file: declaration_file_id(need.declaration), ..need.takes };
                error.with_secondary(span, format!("{text} here"))
            }
        };
    }
    Some(error)
}
