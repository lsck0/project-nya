//! What `-compiler_dump check` shows of a declaration, R-378: its signature, a declared type's layout, a constant's
//! value, a tag's among them, and its body's rows, each as the checker holds it beside the types a row's index finds in
//! the parallel arrays.

use serde_json::{Map, Value, json};

use super::show::constant_value_format;
use super::{CheckedBody, Db, SITE_NONE, SignatureKind, Target, Type, function_symbol, type_name};
use crate::database::{self as queries, Declaration, Instance, declaration_name};
use crate::layout::{LayoutKind, TypeLayout, type_layout};

/// The layout's fields and its line, `size 16 align 8 offsets [0, 8]`.
fn layout_item(layout: &TypeLayout) -> (Value, String) {
    let mut fields = Map::new();
    fields.insert("size".to_owned(), layout.size.into());
    fields.insert("align".to_owned(), layout.align.into());
    let place = match &layout.kind {
        LayoutKind::Struct { offsets } => {
            fields.insert("offsets".to_owned(), offsets.clone().into());
            format!(" offsets {offsets:?}")
        }
        LayoutKind::Union { tag, payload_offset } => {
            fields.insert("tag".to_owned(), tag.name().into());
            fields.insert("payload_offset".to_owned(), (*payload_offset).into());
            format!(" tag {tag} payload_offset {payload_offset}")
        }
        LayoutKind::Niche { tag } => {
            fields.insert("niche".to_owned(), tag.name().into());
            format!(" niche {tag}")
        }
        LayoutKind::Empty
        | LayoutKind::Never
        | LayoutKind::Scalar(_)
        | LayoutKind::Lanes(_)
        | LayoutKind::Pointer
        | LayoutKind::Function
        | LayoutKind::Overlaid
        | LayoutKind::Storage
        | LayoutKind::Cyclic
        | LayoutKind::TooLarge => String::new(),
    };
    let line = format!(" size {} align {}{place}", layout.size, layout.align);
    (Value::Object(fields), line)
}

/// An expression's row and type, the type it converts into when its place wants another, and its trap site.
fn expression_item(db: Db<'_>, body: &CheckedBody, index: usize) -> Value {
    let (written, converted, site) = (body.types[index], body.converted[index], body.sites[index]);
    let mut fields = Map::new();
    fields.insert("row".to_owned(), format!("{:?}", body.expressions[index]).into());
    fields.insert("type".to_owned(), type_name(db, written).into());
    if converted != written {
        fields.insert("converted".to_owned(), type_name(db, converted).into());
    }
    if site != SITE_NONE {
        fields.insert("site".to_owned(), site.into());
    }
    Value::Object(fields)
}

/// A callee's name, a generic one's with the types it is called over, `sum(s32)`.
fn instance_name(db: Db<'_>, instance: Instance) -> String {
    let name = declaration_name(db, instance.declaration(db));
    match instance.arguments(db).as_slice() {
        [] => name.to_owned(),
        arguments => {
            let arguments: Vec<String> = arguments.iter().map(|&argument| type_name(db, argument)).collect();
            format!("{name}({})", arguments.join(", "))
        }
    }
}

/// The body's arrays by name, each row at its index.
fn body_fields(db: Db<'_>, body: &CheckedBody, fields: &mut Map<String, Value>) {
    let type_of = |written: Type| type_name(db, written);
    let mut rows = |name: &str, items: Vec<Value>| {
        fields.insert(name.to_owned(), items.into());
    };
    rows("expression_rows", (0..body.expressions.len()).map(|index| expression_item(db, body, index)).collect());
    let places = body.places.iter().zip(&body.place_types);
    rows("places", places.map(|(row, &at)| json!({ "row": format!("{row:?}"), "type": type_of(at) })).collect());
    rows("statement_rows", body.statements.iter().map(|row| format!("{row:?}").into()).collect());
    rows(
        "blocks",
        body.blocks.iter().map(|block| json!({ "statements": block.statements, "value": block.value })).collect(),
    );
    if let Some(failure) = body.failure {
        rows("failure", vec![json!({ "local": failure.local, "value": failure.value })]);
    }
    let arms =
        body.arms.iter().map(|arm| json!({ "patterns": arm.patterns, "guards": arm.guards, "block": arm.block }));
    rows("arms", arms.collect());
    let patterns = body.patterns.iter().zip(&body.pattern_types);
    rows("patterns", patterns.map(|(row, &at)| json!({ "row": format!("{row:?}"), "type": type_of(at) })).collect());
    rows("guards", body.guards.iter().map(|row| format!("{row:?}").into()).collect());
    let targets = body.targets.iter().map(|target| match target {
        Target::Block => json!({ "kind": "block" }),
        Target::Loop { limit } => json!({ "kind": "loop", "limit": limit }),
    });
    rows("targets", targets.collect());
    let locals = body.locals.iter().map(
        |local| json!({ "type": type_of(local.local_type), "mutable": local.mutable, "addressed": local.addressed }),
    );
    rows("locals", locals.collect());
    rows("callees", body.callees.iter().map(|&callee| instance_name(db, callee).into()).collect());
    if let Some(phase) = body.waits_for {
        fields.insert("waits_for".to_owned(), phase.into());
    }
}

/// The fields and the line of a declaration's `dump` event.
pub(crate) fn declaration_item(db: Db<'_>, declaration: Declaration) -> (Map<String, Value>, String) {
    let signature = queries::declaration_signature(db, declaration);
    let body = queries::body_check(db, Instance::of(db, declaration));
    let name = declaration_name(db, declaration);
    let described = signature.describe(db);
    let (statements, expressions) = (body.statements.len(), body.expressions.len());
    let holder = declaration.owner(db).map(|owner| function_symbol(db, owner));
    let within = holder.as_ref().map(|holder| format!("{holder}.")).unwrap_or_default();
    let mut line = format!("{within}{name} {described} statements {statements} expressions {expressions}");
    let mut fields = Map::new();
    fields.insert("name".to_owned(), name.into());
    fields.insert("ordinal".to_owned(), declaration.ordinal(db).into());
    fields.insert("holder".to_owned(), holder.into());
    fields.insert("signature".to_owned(), described.into());
    fields.insert("statements".to_owned(), statements.into());
    fields.insert("expressions".to_owned(), expressions.into());
    if matches!(
        signature.kind,
        SignatureKind::Struct(_)
            | SignatureKind::Union(_)
            | SignatureKind::Enum(_)
            | SignatureKind::CUnion(_)
            | SignatureKind::Distinct { .. }
    ) {
        let (layout, layout_line) = layout_item(&type_layout(db, Type::named(db, declaration)));
        fields.insert("layout".to_owned(), layout);
        line.push_str(&layout_line);
    }
    if let Some(value) = constant_value_format(db, declaration) {
        line.push_str(&format!(" value {value}"));
        fields.insert("value".to_owned(), value.into());
    }
    if !body.blocks.is_empty() {
        body_fields(db, &body, &mut fields);
        line.push_str(&format!(
            " places {} blocks {} arms {} patterns {} guards {} targets {} locals {}",
            body.places.len(),
            body.blocks.len(),
            body.arms.len(),
            body.patterns.len(),
            body.guards.len(),
            body.targets.len(),
            body.locals.len()
        ));
    }
    (fields, line)
}
