//! The fields of `context`, R-200, that the program's files add to `std.Context`, R-175:
//!
//! 1. `tagged_fields_find` finds the structs of one file that a `#context.Field` or a `#context.State` stands on, from
//!    syntax alone, a query per file.
//! 2. `context_fields_build` puts those of the whole program into one order, which the signature of `std.Context` takes
//!    behind the fields it declares.
//! 3. `context_start_body` is the constant that the context starts as, the default of each of those structs: what
//!    compile time code sees, and the bytes that a program's first thread copies.
//! 4. `context_tag_check` refuses a tag that can make no field, as part of the tag's own check.

use super::generics::{Members, members_of};
use super::literals::literal_field;
use super::names::Scope;
use super::signatures::{ContextField, FieldSignature, Signature, SignatureKind, string_value};
use super::tags::declaration_tags;
use super::values::zero_refusal;
use super::{
    Block, BodyChecker, CONTEXT_NAME, CheckedBody, Db, Expression, Mark, Type, View, marks, program_files, scope_path,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_name, name_intern, name_text,
};
use crate::diagnostic::Code;
use crate::expand;
use crate::precedence;
use crate::query::Seen;
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};
use harness::intern::NameId;

/// The struct whose tag makes a field of the name it states, and the one whose tag makes `STATE_FIELD`.
const FIELD_TAG: &str = "Field";
const STATE_TAG: &str = "State";
/// The field of the struct that the program itself carries in its context.
const STATE_FIELD: &str = "state";

/// A struct that a tag makes a field of the context.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct TaggedField {
    name: NameId,
    declaration: Declaration,
}
const _: () = assert!(size_of::<TaggedField>() == 8);

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).expect("a file and a body have fewer than 2^32 of anything")
}

/// The structs of a file that a tag makes fields of the context, in source order.
pub(crate) fn tagged_fields_find(db: Db<'_>, file: SourceFile) -> Vec<TaggedField> {
    let Ok(source) = std::str::from_utf8(file.text(db).bytes()) else { return Vec::new() };
    let mut found: Vec<TaggedField> = Vec::new();
    for (offset, _) in source.match_indices(&format!("#{CONTEXT_NAME}.")) {
        let Some(declaration) = declaration_around(db, file, count_u32(offset)) else { continue };
        if found.last().is_some_and(|last| last.declaration == declaration) {
            continue;
        }
        let name = declaration_tags(db, declaration).find_map(|tag| field_name_of_tag(db, tag));
        found.extend(name.map(|name| TaggedField { name, declaration }));
    }
    found
}

/// The declaration at the top of a file whose bytes hold `offset`.
fn declaration_around(db: Db<'_>, file: SourceFile, offset: u32) -> Option<Declaration> {
    if let Some(outline) = queries::file_outline(db, file) {
        let holds = |span: [u32; 2]| span[0] <= offset && offset < span[1];
        let entry = outline.entries.iter().find(|entry| holds(entry.span))?;
        return (entry.kind == DeclarationKind::Type).then(|| queries::outline_declaration(db, file, entry));
    }
    let summary = queries::file_summary(db, file);
    let index = summary.declaration_at(offset)?;
    (summary.entries[index].kind == DeclarationKind::Type).then(|| summary.declarations[index])
}

/// The field that a tag makes, by its syntax: `#context.Field.{ name = "ui" }` or `#context.State`.
fn field_name_of_tag(db: Db<'_>, tag: Declaration) -> Option<NameId> {
    let syntax = queries::declaration_syntax(db, tag)?;
    let view = View::new(&syntax);
    let value = view.tag_value_node()?;
    let is_literal = view.kind(value) == NodeKind::Literal;
    let path = if is_literal { view.slot(value, 0)? } else { value };
    let item = view.text(path).strip_prefix(CONTEXT_NAME)?.strip_prefix('.')?;
    match item {
        FIELD_TAG => {
            let name = string_value(&view, literal_field(&view, value, "name")?)?;
            is_field_name(&name).then(|| name_intern(db, &name))
        }
        STATE_TAG => Some(name_intern(db, STATE_FIELD)),
        _ => None,
    }
}

fn is_field_name(name: &str) -> bool {
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    name.chars().all(is_letter) && name.starts_with(|first: char| !first.is_ascii_digit())
}

/// The fields that the program's files add to the context, by the path of the scope that declares each, then by name.
pub(crate) fn context_fields_build(db: Db<'_>) -> Vec<FieldSignature> {
    let tagged = program_files(db).iter().flat_map(|&file| queries::tagged_fields(db, file).to_vec());
    let mut tagged: Vec<TaggedField> = tagged.collect();
    tagged.sort_by_cached_key(|field| {
        let path = scope_path(db, field.declaration.file(db)).into_owned();
        (path, name_text(db, field.name).to_owned(), declaration_name(db, field.declaration).to_owned())
    });
    let as_field = |field: TaggedField| {
        let is_library = queries::is_outlined(db, field.declaration.file(db));
        FieldSignature {
            name: field.name,
            field_type: Type::named(db, field.declaration),
            has_default: true,
            of_context: Some(if is_library { ContextField::TaggedLater } else { ContextField::Tagged }),
            mark: None,
        }
    };
    tagged.into_iter().map(as_field).collect()
}

/// Puts the tagged fields behind those that `std.Context` declares. Of two of one name the first stands, and the tag of
/// the other has the error.
pub(super) fn tagged_fields_append(db: Db<'_>, fields: &mut Vec<FieldSignature>) {
    for field in fields.iter_mut() {
        field.of_context = Some(ContextField::Declared);
    }
    for field in queries::context_fields(db).iter() {
        if fields.iter().all(|held| held.name != field.name) {
            fields.push(field.clone());
        }
    }
}

/// Whether a declaration is the `std.Context` of an outlined file, whose signature leaves its fields' types unread.
pub(super) fn leaves_field_types(db: Db<'_>, file: SourceFile, view: &View<'_>) -> bool {
    let names_context = |mark: Mark<'_>| {
        let item = mark.arguments.first().and_then(|&argument| view.enum_name(argument));
        mark.name == "lang" && item == Some(CONTEXT_NAME)
    };
    marks(view).into_iter().any(names_context) && queries::is_outlined(db, file)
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

    /// The rules of `#context.Field` and `#context.State`, R-200, for a tag of one of those types.
    pub(super) fn context_tag_check(&mut self, node: NodeIndex, written: Type) {
        let Some(context) = queries::language_item(self.db, CONTEXT_NAME) else { return };
        let Some(marker) = written.as_named(self.db).filter(|marker| marker.file(self.db) == context.file(self.db))
        else {
            return;
        };
        let item = declaration_name(self.db, marker);
        if item != FIELD_TAG && item != STATE_TAG {
            return;
        }
        let Some(tagged) = self.holder.declaration(self.db).owner(self.db) else { return };
        if let Some(message) = self.context_tag_misuse(item, tagged) {
            self.error(Code::KindWrong, message, self.view.span(node), "makes no field");
            return;
        }
        let tagged_type = Type::named(self.db, tagged);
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
        let Some(field) = declaration_tags(self.db, tagged).find_map(|tag| field_name_of_tag(self.db, tag)) else {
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
        let held = fields.iter().find(|held| held.name == field)?;
        if held.field_type.as_named(self.db) == Some(tagged) {
            return None;
        }
        Some(format!("the context has a field `{}` already", name_text(self.db, field)))
    }
}
