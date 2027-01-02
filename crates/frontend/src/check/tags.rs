//! Tags, R-073: the value a `#` gives, and `meta.tag_find`, which reads one back.
//!
//! A tag goes through the steps of a constant without a name:
//! 1. `declaration_tags_collect` of `summary.rs` finds the tags in a declaration's syntax, and `body_summary` keeps
//!    each as a declaration of its own.
//! 2. `tag_value_check` checks what stands behind the `#` and gives the tag its type.
//! 3. `database::constant_value` evaluates it, as it does every constant.
//! 4. `tag_find_call_check` turns `meta.tag_find(T, Tag)` into a read of the first tag of that type.

use harness::intern::NameId;

use super::generics::{Members, members_of};
use super::test_functions::test_misuse;
use super::{BodyChecker, Db, Expression, Type, View, constant_type, declaration_kind, is_meta_handle, marks_before};
use crate::database::{self as queries, Declaration, DeclarationKind, TAG_NAME_START, name_intern, name_text};
use crate::diagnostic::{Code, Diagnostic};
use crate::meta::tagged_constant;
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};

impl BodyChecker<'_> {
    /// A tag's value, any struct value, R-073: an expression of one, a struct's bare name for the literal that leaves
    /// every field to its default, or a function's for a call without arguments, `#test`.
    pub(super) fn tag_value_check(&mut self, node: NodeIndex) -> u32 {
        let value = match self.path_declaration_kind(node) {
            Some(DeclarationKind::Type) => self.tag_from_type_name(node),
            Some(DeclarationKind::Function) => self.call_with_arguments_check(node, &[], node, None),
            _ => self.expression_check(node, None),
        };
        let written = self.type_of(value);
        if written.is_error() {
            return value;
        }
        if !self.is_struct(written) {
            return self.tag_not_struct_report(node, written);
        }
        self.test_tag_check(node, written);
        if let Some(item) = self.context_tag_find(written) {
            self.context_tag_check(node, item);
        } else if self.has_tag_check(written) {
            let around = self.seen.form_begin(|| self.view.span(node));
            self.value_waits("P5");
            self.seen.form_end(around);
        }
        value
    }

    /// Whether a tag type attaches a `check` over the declaration a tag stands before, R-175, which runs from P5 on.
    fn has_tag_check(&self, written: Type) -> bool {
        self.type_candidates(written, "check").iter().any(|candidate| {
            let target = candidate.signature.function().and_then(|function| function.parameters.get(1));
            target.is_some_and(|&target| is_meta_handle(self.db, target))
        })
    }

    /// The rule of `#test`, R-009, for a tag of that type: it stands on a function whose return says how it went.
    fn test_tag_check(&mut self, node: NodeIndex, written: Type) {
        let marker = queries::language_item(self.db, "test_tag");
        if written.as_named(self.db).is_none_or(|declaration| Some(declaration) != marker) {
            return;
        }
        let Some(tagged) = self.holder.declaration(self.db).owner(self.db) else { return };
        if tagged.owner(self.db).is_some() {
            harness::not_supported("P7");
        }
        if let Some(message) = test_misuse(self.db, tagged) {
            self.error(Code::ReturnInvalid, message, self.view.span(node), "no test");
        }
    }

    /// The kind of the declaration a path names, `None` for any other expression.
    fn path_declaration_kind(&self, node: NodeIndex) -> Option<DeclarationKind> {
        let (names, walk) = self.path_find(node)?;
        // A longer path goes on into a value's members.
        if walk.steps.len() < names.len() {
            return None;
        }
        declaration_kind(self.db, walk.found.declaration()?)
    }

    fn tag_from_type_name(&mut self, node: NodeIndex) -> u32 {
        let written = self.type_read(node);
        if written.is_error() {
            return self.error_expression();
        }
        if !self.is_struct(written) {
            return self.tag_not_struct_report(node, written);
        }
        self.struct_of_defaults_check(node, written)
    }

    fn is_struct(&self, written: Type) -> bool {
        written.as_declared(self.db).is_some()
            && matches!(members_of(self.db, written), Members::Fields(_) | Members::Error)
    }

    fn tag_not_struct_report(&mut self, node: NodeIndex, written: Type) -> u32 {
        let message = format!("a tag is a struct value, and this is of type `{}`", self.name(written));
        let error = Diagnostic::error(Code::KindWrong, message)
            .with_primary(self.view.span(node), "no struct value")
            .with_help(
                "declare a struct that says what the tag means, and write its literal, `#Bounds.{ maximum = 1 }`",
            );
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// `meta.tag_find(T, Tag)`, R-175: the value of the first tag of type `Tag` before the declaration of `T`, `.none`
    /// without one. A type the language declares carries none, nor does a pointer to a tagged one.
    pub(super) fn tag_find_call_check(&mut self, target: NodeIndex, tag: NodeIndex) -> u32 {
        let site = self.view.start(tag);
        let (target, wanted) = (self.type_read(target), self.type_read(tag));
        if target.is_error() || wanted.is_error() {
            return self.error_expression();
        }
        if !self.is_struct(wanted) {
            return self.tag_not_struct_report(tag, wanted);
        }
        let Some(result) = self.tag_option_type(wanted, tag) else { return self.error_expression() };
        let Ok(found) = self.tag_of_type_find(target, wanted) else { return self.error_expression() };
        let payload = found.map(|tag| self.constant_read_push(tag, wanted, site));
        let index = self.option_variant(result, payload.is_some());
        self.push(Expression::Variant { index, payload }, result)
    }

    /// `meta.tagged(Tag)`, R-175: the constant that holds every declaration with a tag of type `Tag`. Its type is known
    /// without the set, so the check of what reads it does not depend on it.
    pub(super) fn tagged_check(&mut self, node: NodeIndex, tag: NodeIndex) -> u32 {
        let wanted = self.type_read(tag);
        if wanted.is_error() {
            return self.error_expression();
        }
        if !self.is_struct(wanted) {
            return self.tag_not_struct_report(tag, wanted);
        }
        // The declaration of `meta.tagged` has the error where either is missing.
        let Some(constant) = tagged_constant(self.db, wanted) else { return self.error_expression() };
        let Some(written) = constant_type(self.db, constant) else { return self.error_expression() };
        let (callee, site) = (self.callee_index(constant), self.view.start(node));
        let place = self.named_place(callee, written, site);
        self.push_at(Expression::Read(place), written, site)
    }

    /// `Option(wanted)`, the type of what `meta.tag_find` gives, or the error of a `language/core.nl` without `Option`.
    fn tag_option_type(&mut self, wanted: Type, tag: NodeIndex) -> Option<Type> {
        let Some(option) = queries::language_item(self.db, "option") else {
            let message = "a tag that may be missing is an `Option`, and `language/core.nl` marks no `@lang(.option)`";
            self.error(Code::LanguageItemInvalid, message.to_owned(), self.view.span(tag), "a tag");
            return None;
        };
        Some(Type::declared(self.db, option, &[wanted]))
    }

    /// The first tag of type `wanted` before the declaration of `target`.
    fn tag_of_type_find(&self, target: Type, wanted: Type) -> Result<Option<Declaration>, TagInError> {
        let Some((declaration, _)) = target.as_declared(self.db) else { return Ok(None) };
        for tag in declaration_tags(self.db, declaration) {
            match queries::declaration_signature(self.db, tag).constant() {
                Some(written) if written == wanted => return Ok(Some(tag)),
                Some(_) => {}
                None => return Err(TagInError),
            }
        }
        Ok(None)
    }
}

/// A tag in error, which may be the one asked for; its own error is the report.
struct TagInError;

/// The tags before the declaration itself, in source order.
pub(crate) fn declaration_tags(db: Db<'_>, declaration: Declaration) -> impl Iterator<Item = Declaration> + use<> {
    let names = queries::body_declarations(db, declaration).names.clone();
    let own = names.named(TAG_NAME_START.encode_utf8(&mut [0; 4]));
    own.map(move |position| names.ordered(position).declaration)
}

// ------------------------------------------------------------------------------- what stands before a type's members

/// A mark before a type's declaration or, with its name, before a member, R-072: `gpu.uniform` whatever name the module
/// imports `std/gpu` under, a mark of the language its name alone.
pub(crate) struct NamedMark {
    pub(crate) member: Option<NameId>,
    pub(crate) name: String,
}

/// A tag before a type's declaration or, with its name, before a member, and the type of its value.
pub(crate) struct NamedTag {
    pub(crate) member: Option<NameId>,
    pub(crate) declaration: Declaration,
    pub(crate) written: Type,
}

const _: () = assert!(size_of::<NamedMark>() == 32);
const _: () = assert!(size_of::<NamedTag>() == 16);

/// The marks of a type's declaration in source order, its own before those of its members.
pub(crate) fn named_marks(db: Db<'_>, declaration: Declaration) -> Vec<NamedMark> {
    let Some(syntax) = queries::declaration_syntax(db, declaration) else { return Vec::new() };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|declared| view.slot(declared, 2));
    let members =
        value.filter(|&value| matches!(view.kind(value), NodeKind::Struct | NodeKind::Union | NodeKind::Enum));
    let members = members.and_then(|value| view.slot(value, 2)).map_or_else(Vec::new, |list| view.children(list));
    let mut found = Vec::new();
    let mut marks_add = |member: Option<NameId>, item: NodeIndex| {
        for mark in marks_before(&view, item) {
            // Only `std/gpu` declares marks, whatever name it is imported under.
            let name = match mark.name.rsplit_once('.') {
                Some((_, name)) => format!("gpu.{name}"),
                None => mark.name.to_owned(),
            };
            found.push(NamedMark { member, name });
        }
    };
    marks_add(None, SyntaxTree::ROOT);
    for member in members.into_iter().filter(|&member| view.kind(member) == NodeKind::Annotated) {
        let name = view.slot(member, 1).and_then(|item| view.slot(item, 0));
        if let Some(name) = name {
            marks_add(Some(name_intern(db, view.token_text(name))), member);
        }
    }
    found
}

/// The tags of a type's declaration, its own before those of `members`, in their order. One in error has no value, and
/// its own error is the report.
pub(crate) fn named_tags(db: Db<'_>, declaration: Declaration, members: &[NameId]) -> Vec<NamedTag> {
    let names = queries::body_declarations(db, declaration).names.clone();
    let mut found = Vec::new();
    for member in std::iter::once(None).chain(members.iter().copied().map(Some)) {
        let name = format!("{TAG_NAME_START}{}", member.map_or("", |member| name_text(db, member)));
        for position in names.named(&name) {
            let declaration = names.ordered(position).declaration;
            if let Some(written) = queries::declaration_signature(db, declaration).constant() {
                found.push(NamedTag { member, declaration, written });
            }
        }
    }
    found
}
