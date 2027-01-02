//! The fields of `context`, R-200, that the program's files add to `std.Context`, R-175:
//!
//! 1. `tagged_fields_find` finds the structs of one file that a `#context.Field` or a `#context.State` stands on, from
//!    syntax alone, as part of the file's job of a load and after each edit of the file.
//! 2. `tagged_fields_order` puts those of the whole program into the one order that the program holds them in.
//! 3. `tagged_fields_append` puts them behind the fields that `std.Context` declares, in its signature.
//! 4. `context_start_body` is the constant that the context starts as, the default of each of those structs: what
//!    compile time code sees, and the bytes that a program's first thread copies.
//! 5. `context_tag_check` refuses a tag that can make no field, as part of the tag's own check.

use std::collections::BTreeSet;

use super::generics::{Members, members_of};
use super::literals::literal_field;
use super::names::Scope;
use super::signatures::{ContextField, FieldSignature, Signature, SignatureKind};
use super::values::{is_cyclic, zero_refusal};
use super::{Block, BodyChecker, CONTEXT_NAME, CheckedBody, Db, Expression, Type, View, scope_path};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_name, name_intern, name_text,
};
use crate::diagnostic::{Code, Diagnostic};
use crate::expand;
use crate::layout;
use crate::precedence;
use crate::query::Seen;
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};
use harness::intern::NameId;

/// The struct whose tag makes a field of the name it states, and the one whose tag makes `STATE_FIELD`.
const FIELD_TAG: &str = "Field";
const STATE_TAG: &str = "State";
/// The field of the struct that the program itself carries in its context.
const STATE_FIELD: &str = "state";

/// A struct whose tag makes a field of the context, unless its name `is_taken` by an earlier one's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TaggedField {
    name: NameId,
    pub(crate) declaration: Declaration,
    is_taken: bool,
}
const _: () = assert!(size_of::<TaggedField>() == 12);

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).expect("a file and a body have fewer than 2^32 of anything")
}

/// Gives `take` each struct of a file that a tag makes a field of the context, in source order.
pub(crate) fn tagged_fields_find<Take>(db: Db<'_>, file: SourceFile, mut take: Take)
where
    Take: FnMut(TaggedField),
{
    let Ok(source) = std::str::from_utf8(file.text(db).bytes()) else { return };
    let mut last = None;
    let named = source.match_indices(CONTEXT_NAME).map(|(offset, _)| offset);
    for offset in named.filter(|&offset| source[..offset].ends_with('#')) {
        let Some(declaration) = declaration_around(db, file, count_u32(offset)) else { continue };
        if last.replace(declaration) == Some(declaration) {
            continue;
        }
        if let Some(name) = field_name_of(db, declaration) {
            take(TaggedField { name, declaration, is_taken: false });
        }
    }
}

/// The declaration at the top of a file whose bytes hold `offset`.
fn declaration_around(db: Db<'_>, file: SourceFile, offset: u32) -> Option<Declaration> {
    if let Some(outline) = queries::file_outline(db, file) {
        let holds = |span: [u32; 2]| span[0] <= offset && offset < span[1];
        let index = outline.entries.partition_point(|entry| entry.span[0] <= offset).checked_sub(1)?;
        let entry = outline.entries.get(index).filter(|entry| holds(entry.span))?;
        return (entry.kind == DeclarationKind::Type).then(|| queries::outline_declaration(db, file, entry));
    }
    let summary = queries::file_summary(db, file);
    let index = summary.declaration_at(offset)?;
    (summary.entries[index].kind == DeclarationKind::Type).then(|| summary.declarations[index])
}

/// The field that the tags before a struct make, by their syntax.
fn field_name_of(db: Db<'_>, tagged: Declaration) -> Option<NameId> {
    let syntax = queries::declaration_syntax(db, tagged)?;
    let view = View::new(&syntax);
    if view.kind(SyntaxTree::ROOT) != NodeKind::Annotated {
        return None;
    }
    let annotations = view.slot(SyntaxTree::ROOT, 0)?;
    view.tree.children(annotations).find_map(|annotation| field_name_of_tag(db, &view, annotation))
}

/// The field that a tag makes: `#context.Field.{ name = "ui" }` or `#context.State`.
fn field_name_of_tag(db: Db<'_>, view: &View<'_>, tag: NodeIndex) -> Option<NameId> {
    let value = view.slot(tag, 0).filter(|_| view.kind(tag) == NodeKind::Tag)?;
    let is_literal = view.kind(value) == NodeKind::Literal;
    let path = if is_literal { view.slot(value, 0)? } else { value };
    let item = view.text(path).strip_prefix(CONTEXT_NAME)?.strip_prefix('.')?;
    match item {
        FIELD_TAG => {
            let written = view.text(literal_field(view, value, "name")?);
            let name = written.strip_prefix('"')?.strip_suffix('"')?;
            is_field_name(name).then(|| name_intern(db, name))
        }
        STATE_TAG => Some(name_intern(db, STATE_FIELD)),
        _ => None,
    }
}

fn is_field_name(name: &str) -> bool {
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    name.chars().all(is_letter) && name.starts_with(|first: char| !first.is_ascii_digit())
}

/// Puts the tagged structs of a program into the order of the context's fields, by the path of the scope that declares
/// each, then by name. Of those of one name the first is the field, and the tag of any other has the error.
pub(crate) fn tagged_fields_order(db: Db<'_>, tagged: &mut [TaggedField]) {
    let path = |field: &TaggedField| scope_path(db, field.declaration.file(db));
    let named = |field: &TaggedField| {
        (name_text(db, field.name), declaration_name(db, field.declaration), field.declaration.ordinal(db))
    };
    let by_place = |left: &TaggedField, right: &TaggedField| {
        path(left).cmp(&path(right)).then_with(|| named(left).cmp(&named(right)))
    };
    let by_name = |left: &TaggedField, right: &TaggedField| name_text(db, left.name).cmp(name_text(db, right.name));
    tagged.sort_unstable_by(|left, right| by_name(left, right).then_with(|| by_place(left, right)));
    for of_one_name in tagged.chunk_by_mut(|left, right| left.name == right.name) {
        for (position, field) in of_one_name.iter_mut().enumerate() {
            field.is_taken = position > 0;
        }
    }
    tagged.sort_unstable_by(by_place);
}

/// A tagged struct of one database in another that holds the same file as `file`.
pub(crate) fn tagged_field_copy(from: Db<'_>, to: Db<'_>, field: TaggedField, file: SourceFile) -> TaggedField {
    let TaggedField { name, declaration, is_taken } = field;
    let declared = name_intern(to, declaration_name(from, declaration));
    let copied = Declaration::new(to, file, None, declared, declaration.signature(from), declaration.ordinal(from));
    TaggedField { name: name_intern(to, name_text(from, name)), declaration: copied, is_taken }
}

/// Puts the tagged fields behind those that `std.Context` declares. A tag that names a declared one has the error.
pub(super) fn tagged_fields_append(db: Db<'_>, fields: &mut Vec<FieldSignature>) {
    for field in fields.iter_mut() {
        field.of_context = Some(ContextField::Declared);
    }
    let declared_count = fields.len();
    let tagged = queries::tagged_fields(db);
    fields.reserve_exact(tagged.len());
    for field in tagged {
        if field.is_taken || fields[..declared_count].iter().any(|declared| declared.name == field.name) {
            continue;
        }
        let is_library = queries::is_outlined(db, field.declaration.file(db));
        fields.push(FieldSignature {
            name: field.name,
            field_type: Type::named(db, field.declaration),
            has_default: true,
            of_context: Some(if is_library { ContextField::TaggedLater } else { ContextField::Tagged }),
            mark: None,
        });
    }
}

/// Whether a declaration is the `std.Context` of an outlined file, whose signature leaves its fields' types unread. It is
/// asked of every type with a mark or a tag, so it reads `@lang(.context)` from the tree, without a list of the marks.
pub(super) fn leaves_field_types(db: Db<'_>, file: SourceFile, view: &View<'_>) -> bool {
    if view.kind(SyntaxTree::ROOT) != NodeKind::Annotated {
        return false;
    }
    let Some(annotations) = view.slot(SyntaxTree::ROOT, 0) else { return false };
    let mut marks = view.tree.children(annotations).filter(|&node| view.kind(node) != NodeKind::Tag);
    marks.any(|mark| language_item_marked(view, mark) == Some(CONTEXT_NAME)) && queries::is_outlined(db, file)
}

/// The item that a mark names if it is a `@lang`.
fn language_item_marked<'syntax>(view: &View<'syntax>, mark: NodeIndex) -> Option<&'syntax str> {
    let call = view.slot(mark, 0).filter(|&operand| view.kind(operand) == NodeKind::Call)?;
    view.slot(call, 0).filter(|&name| view.text(name) == "lang")?;
    let item = view.tree.children(view.slot(call, 1)?).next()?;
    view.enum_name(item)
}

/// The type of the field `index` of a struct's value, which the signature of `std.Context` leaves to be read here.
pub(crate) fn field_type_of(db: Db<'_>, object: Type, fields: &[FieldSignature], index: usize) -> Type {
    let field = &fields[index];
    if field.of_context != Some(ContextField::Declared) || !field.field_type.is_error() {
        return field.field_type;
    }
    object.as_named(db).map_or(Type::ERROR, |context| queries::context_field_type(db, context, count_u32(index)))
}

/// The struct whose tag made the field `index` of `owner`, `None` for a field that its struct declares.
pub(crate) fn tagged_field_declaration(db: Db<'_>, owner: Declaration, index: usize) -> Option<Declaration> {
    let SignatureKind::Struct(fields) = &queries::declaration_signature(db, owner).kind else { return None };
    fields.get(index).filter(|field| field.is_tagged())?.field_type.as_named(db)
}

/// Whether a signature is that of `std.Context`, which is a constant too: what the context starts as.
pub(super) fn is_context(signature: &Signature) -> bool {
    signature.item == Some(CONTEXT_NAME)
}

/// The value the context starts as: each tagged field from the default of its struct. One whose default waits for a
/// later phase is zero bytes that nothing reads, since a body that names it waits too, `context_field_reached`, and a
/// field without room has no value.
// temporary(empty_context): until P5
pub(super) fn context_start_body(db: Db<'_>, context: Instance) -> CheckedBody {
    let declaration = context.declaration(db);
    let Some(expanded) = expand::expanded_build(db, declaration) else { return CheckedBody::refused(Vec::new()) };
    let written = Type::named(db, declaration);
    let Members::Fields(fields) = members_of(db, written) else { return CheckedBody::refused(Vec::new()) };
    let (view, folded) = (View::core(&expanded), precedence::copy_chains_fold(db, &expanded.syntax));
    let scope = Scope::of(db, declaration);
    let mut checker = BodyChecker::new(db, context, scope, view, &folded, Type::ERROR, Seen::NOTHING);
    checker.in_constant = true;
    let mut pairs = Vec::with_capacity(2 * fields.len());
    for (index, field) in fields.iter().enumerate() {
        if !field.has_room() {
            continue;
        }
        let value = match starts_from_default(db, field.field_type) {
            true => checker.default_value(SyntaxTree::ROOT, field.field_type),
            false => checker.push(Expression::Zero, field.field_type),
        };
        pairs.extend([count_u32(index), value]);
    }
    let value = checker.struct_push(pairs, written);
    let statements = [count_u32(checker.body.statements.len()); 2];
    checker.body.blocks.push(Block { statements, value: Some(value) });
    // A struct without a default has the error at its tag, `context_tag_misuse`.
    checker.body.diagnostics.clear();
    checker.body
}

/// Whether the default of a tagged struct is one that can be computed today. An error of it is the struct's own.
fn starts_from_default(db: Db<'_>, tagged: Type) -> bool {
    let Some(declaration) = tagged.as_named(db) else { return false };
    let checked = queries::body_check(db, Instance::of(db, declaration));
    checked.is_clean() && checked.waits_for.is_none()
}

/// Whether a struct holds `wanted` by value, at any depth.
fn holds_by_value(db: Db<'_>, holder: Type, wanted: Type) -> bool {
    let mut met = BTreeSet::from([holder.index()]);
    let mut open = vec![holder];
    while let Some(held) = open.pop() {
        if held == wanted {
            return true;
        }
        open.extend(layout::types_held(db, held).into_iter().filter(|part| met.insert(part.index())));
    }
    false
}

/// The error of a struct that holds the context by value, whose field its tag makes it.
fn context_held_error(db: Db<'_>, tagged: Declaration) -> Diagnostic {
    let name = declaration_name(db, tagged);
    let message =
        format!("`{name}` needs itself to be computed: it holds the context, and its tag makes it a field there");
    Diagnostic::error(Code::NeedsItself, message)
        .with_note("a pointer, `*std.Context`, holds none of the context's bytes")
}

impl BodyChecker<'_> {
    /// Notes what a body needs of the context's field that it names: one without room waits for what fills it, and a
    /// tagged one for what its default waits for.
    pub(super) fn context_field_reached(&mut self, field: &FieldSignature) {
        let waits_for = match field.of_context {
            None => return,
            Some(ContextField::Declared | ContextField::TaggedLater) => Some("P5"),
            Some(ContextField::Tagged) => field
                .field_type
                .as_named(self.db)
                .and_then(|declaration| queries::body_check(self.db, Instance::of(self.db, declaration)).waits_for),
        };
        self.body.waits_for = self.body.waits_for.or(waits_for);
    }

    /// The name in `std/context` of a tag's type, if it is one of the two that make a field.
    pub(super) fn context_tag_find(&self, written: Type) -> Option<&'static str> {
        let context = queries::language_item(self.db, CONTEXT_NAME)?;
        let marker = written.as_named(self.db).filter(|marker| marker.file(self.db) == context.file(self.db))?;
        let name = declaration_name(self.db, marker);
        [FIELD_TAG, STATE_TAG].into_iter().find(|&item| item == name)
    }

    /// The rules of `#context.Field` and `#context.State`, R-200, for a tag of the type `item`. They say what the `check`
    /// of either in `std/context` does, so no such tag waits for one to run.
    pub(super) fn context_tag_check(&mut self, node: NodeIndex, item: &str) {
        let Some(context) = queries::language_item(self.db, CONTEXT_NAME) else { return };
        let Some(tagged) = self.holder.declaration(self.db).owner(self.db) else { return };
        if let Some(message) = self.context_tag_misuse(item, tagged) {
            self.error(Code::KindWrong, message, self.view.span(node), "makes no field");
            return;
        }
        let tagged_type = Type::named(self.db, tagged);
        // Its bytes have no end, and no walk over them either.
        if is_cyclic(self.db, tagged_type) {
            if holds_by_value(self.db, tagged_type, Type::named(self.db, context)) {
                let error = context_held_error(self.db, tagged).with_primary(self.view.span(node), "makes the field");
                self.body.diagnostics.push(error);
            }
            return;
        }
        let refusal = zero_refusal(self.db, tagged_type).filter(|_| !self.is_default_declared(tagged_type));
        if let Some(refusal) = refusal {
            self.refuse(
                node,
                tagged_type,
                "is a field of the context, which has neither a default nor a zero",
                refusal,
            );
        }
    }

    /// Why a tag can make no field of the struct it stands on.
    fn context_tag_misuse(&self, item: &str, tagged: Declaration) -> Option<String> {
        if tagged.owner(self.db).is_some() {
            return Some("a field of the context is a struct at the top of its file".to_owned());
        }
        let signature = queries::declaration_signature(self.db, tagged);
        if !matches!(signature.kind, SignatureKind::Struct(_)) || !signature.parameters.is_empty() {
            return Some("a field of the context is a struct without compile time parameters".to_owned());
        }
        let Some(field) = queries::tagged_fields(self.db).iter().find(|field| field.declaration == tagged) else {
            return Some(match item {
                STATE_TAG => "the program's state is tagged `#context.State`, by that name".to_owned(),
                _ => "a field of the context is tagged `#context.Field.{ name = \"ui\" }`, by that name and with a \
                      field's name as its text"
                    .to_owned(),
            });
        };
        let context = queries::language_item(self.db, CONTEXT_NAME)?;
        let signature = queries::declaration_signature(self.db, context);
        let SignatureKind::Struct(fields) = &signature.kind else { return None };
        let mut declared = fields.iter().take_while(|held| held.of_context == Some(ContextField::Declared));
        if !field.is_taken && !declared.any(|held| held.name == field.name) {
            return None;
        }
        Some(format!("the context has a field `{}` already", name_text(self.db, field.name)))
    }
}
