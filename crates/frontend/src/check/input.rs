//! The lowering's input: one function's checked body with its types resolved to shapes and layouts, flat arrays the
//! lowering reads and nothing else.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{CheckedBody, Db, Implementation, SignatureKind, Type, TypeKey, scope_path, type_symbol};
use crate::database::{self as queries, Declaration, declaration_index, declaration_name, name_text};
use crate::lang::Scalar;
use crate::layout::{LayoutKind, type_layout};
use harness::log::Level;

/// How the lowering lays out a type, the checker's answer so the lowering reads no type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// No bytes: `void`.
    Void,
    /// No value either: `noreturn`, R-060, after which nothing runs.
    Never,
    Scalar(Scalar),
    /// A pointer or a function value.
    Pointer,
    /// A struct or union by its index in `FunctionInput::aggregates`.
    Aggregate(u32),
}
const _: () = assert!(size_of::<Shape>() == 8);

/// An aggregate's size and alignment and its parts, a range of `FunctionInput::parts`: a struct's fields in
/// declaration order, or a union's tag and then each variant's payload, all at the payload area's offset, a variant
/// without one of the shape `Void`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AggregateLayout {
    pub align: u32,
    pub parts: [u32; 2],
    pub size: u64,
}
const _: () = assert!(size_of::<AggregateLayout>() == 24);

/// A function a body names: its symbol, a range of `FunctionInput::text`, whether it is a C function, and the shape
/// of its result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CalleeInput {
    pub symbol: [u32; 2],
    pub c: bool,
    pub result: Shape,
}
const _: () = assert!(size_of::<CalleeInput>() == 20);

/// What code turns an expression's value into the one its place wants, `CheckedBody::converted`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Conversion {
    /// None: the types are one, or a `*mut T` passes as a `*T`.
    Same,
    /// A pointer read as its pointee, of this shape, R-283.
    Pointee(Shape),
    /// An integer widened to this scalar, R-031.
    Widen(Scalar),
}
const _: () = assert!(size_of::<Conversion>() == 8);

/// What the lowering reads for one function, position-free: its stable symbol, the shapes of its result and of each
/// expression, place and local, its checked body, each callee by the body's callee index, and the layout of every
/// aggregate it touches, one after the aggregates it holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionInput {
    pub symbol: String,
    /// The shapes of the parameters, the first locals.
    pub parameters: Vec<Shape>,
    pub result: Shape,
    pub body: Arc<CheckedBody>,
    /// Each expression's shape before its conversion, at its index in the body.
    pub shapes: Vec<Shape>,
    pub conversions: Vec<Conversion>,
    /// Each place's shape, at its index in the body.
    pub places: Vec<Shape>,
    /// Each local's shape, at its index in the body.
    pub locals: Vec<Shape>,
    pub callees: Vec<CalleeInput>,
    pub aggregates: Vec<AggregateLayout>,
    /// Each part's offset and shape, one aggregate's after another.
    pub parts: Vec<(u64, Shape)>,
    /// The callees' symbols, one after another.
    pub text: String,
}

impl FunctionInput {
    pub fn callee_symbol(&self, callee: &CalleeInput) -> &str {
        &self.text[callee.symbol[0] as usize..callee.symbol[1] as usize]
    }

    pub fn aggregate_parts(&self, layout: &AggregateLayout) -> &[(u64, Shape)] {
        &self.parts[layout.parts[0] as usize..layout.parts[1] as usize]
    }
}

/// The function's stable symbol, R-025: `<scope path>.<name>(<parameter types>) -> <result type>`, a C function's
/// its C symbol, R-057.
pub fn function_symbol(db: Db<'_>, declaration: Declaration) -> String {
    let signature = queries::declaration_signature(db, declaration);
    let path = declaration_path(db, declaration);
    let Some(function) = signature.function() else { return path };
    if let Implementation::CImport { symbol, .. } = &function.implementation {
        return name_text(db, *symbol).to_owned();
    }
    let parameters: Vec<String> = function.parameters.iter().map(|parameter| type_symbol(db, *parameter)).collect();
    format!("{path}({}) -> {}", parameters.join(", "), type_symbol(db, function.result))
}

/// A declaration's symbol up to its parameter types, `<scope path>.<name>`, an operator's signature alone read for the
/// type its name holds.
pub fn declaration_path(db: Db<'_>, declaration: Declaration) -> String {
    let scope = scope_path(db, declaration.file(db));
    let name = declaration_name(db, declaration);
    if !name.is_empty() {
        return format!("{scope}.{name}");
    }
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Operator(operator) => {
            let owner = type_symbol(db, operator.owner);
            match name_text(db, operator.operator) {
                "" => format!("{scope}.{owner}.(_)"),
                symbol => format!("{scope}.{owner}.(_ {symbol} _)"),
            }
        }
        _ => format!("{scope}."),
    }
}

/// The text every use of a declaration holds: its name, an operator's symbol, or the `(` of a conversion.
pub(crate) fn written_as(db: Db<'_>, declaration: Declaration) -> String {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Operator(operator) => match name_text(db, operator.operator) {
            "" => "(".to_owned(),
            symbol => symbol.to_owned(),
        },
        _ => declaration_name(db, declaration).to_owned(),
    }
}

/// The input of a function whose body checked clean and whose types have a size, `None` for any other declaration, one
/// of a file that did not parse, whose text a recovery may have guessed, one duplicating another, one that calls or
/// holds a declaration whose own signature is an error, reported where it stands, and one that touches the error type
/// among them: a name an imported file that did not parse may have declared is an error without a diagnostic.
pub(crate) fn function_input_build(db: Db<'_>, declaration: Declaration) -> Option<FunctionInput> {
    if !queries::declaration_lowers(db, declaration) {
        return None;
    }
    let signature = queries::declaration_signature(db, declaration);
    let function = signature.function()?;
    if function.implementation != Implementation::Body || !signature.diagnostics.is_empty() {
        return None;
    }
    let body = queries::body_check(db, declaration);
    if !body.is_clean() {
        return None;
    }
    let mut shapes = Shapes { db, aggregates: Vec::new(), parts: Vec::new(), known: BTreeMap::new(), sized: true };
    let mut text = String::new();
    let mut callees = Vec::with_capacity(body.callees.len());
    for &callee in &body.callees {
        let callee_signature = queries::declaration_signature(db, callee);
        let callee_function = callee_signature.function()?;
        if !callee_signature.diagnostics.is_empty()
            || callee_function.parameters.iter().any(|written| written.is_error())
        {
            return None;
        }
        let start = text.len() as u32;
        text.push_str(&function_symbol(db, callee));
        callees.push(CalleeInput {
            symbol: [start, text.len() as u32],
            c: matches!(callee_function.implementation, Implementation::CImport { .. }),
            result: shapes.shape(callee_function.result),
        });
    }
    let parameters: Vec<Shape> = function.parameters.iter().map(|&parameter| shapes.shape(parameter)).collect();
    if shapes.sized && parameters.iter().any(|parameter| matches!(parameter, Shape::Void | Shape::Never)) {
        harness::not_supported("P1a");
    }
    let result = shapes.shape(function.result);
    let conversions = body.types.iter().zip(&body.converted).map(|(&from, &to)| shapes.conversion(from, to)).collect();
    let expressions = body.types.iter().map(|&written| shapes.shape(written)).collect();
    let places = body.place_types.iter().map(|&written| shapes.shape(written)).collect();
    let locals = body.locals.iter().map(|local| shapes.shape(local.local_type)).collect();
    if !shapes.sized {
        return None;
    }
    let symbol = function_symbol(db, declaration);
    harness::log!(Level::Debug, "check.input", text = &symbol);
    harness::counter!("check.inputs", 1);
    Some(FunctionInput {
        symbol,
        parameters,
        result,
        shapes: expressions,
        conversions,
        places,
        locals,
        callees,
        aggregates: shapes.aggregates,
        parts: shapes.parts,
        text,
        body,
    })
}

/// The shapes of one function's types and the layouts of the aggregates among them.
struct Shapes<'shapes> {
    db: Db<'shapes>,
    aggregates: Vec<AggregateLayout>,
    parts: Vec<(u64, Shape)>,
    /// Each aggregate's index, by its declaration's index.
    known: BTreeMap<u32, u32>,
    /// Whether every type met has a size: the declaration of one without reports it, R-198, R-330, and the error type
    /// has none.
    sized: bool,
}

impl Shapes<'_> {
    /// A type's shape, adding the layout of an aggregate it is, and before it those of the aggregates it holds.
    fn shape(&mut self, written: Type) -> Shape {
        if let Some(scalar) = written.as_scalar() {
            return Shape::Scalar(scalar);
        }
        if written.is_error() {
            self.sized = false;
            return Shape::Void;
        }
        let TypeKey::Named(declaration) = *written.key(self.db) else { return Shape::Pointer };
        if let Some(&index) = self.known.get(&declaration_index(declaration)) {
            return Shape::Aggregate(index);
        }
        let signature = queries::declaration_signature(self.db, declaration);
        if signature.kind == SignatureKind::Error || !signature.diagnostics.is_empty() {
            self.sized = false;
            return Shape::Void;
        }
        let layout = type_layout(self.db, written);
        let parts: Vec<(u64, Shape)> = match &layout.kind {
            LayoutKind::Empty => return Shape::Void,
            LayoutKind::Never => return Shape::Never,
            LayoutKind::Cyclic | LayoutKind::TooLarge => {
                self.sized = false;
                return Shape::Void;
            }
            LayoutKind::Scalar(scalar) => return Shape::Scalar(*scalar),
            LayoutKind::Pointer => return Shape::Pointer,
            LayoutKind::Struct { offsets } => {
                let SignatureKind::Struct(fields) = &signature.kind else { return Shape::Void };
                offsets.iter().zip(fields).map(|(&offset, field)| (offset, self.shape(field.field_type))).collect()
            }
            LayoutKind::Union { tag, payload_offset } => {
                let SignatureKind::Union(variants) = &signature.kind else { return Shape::Void };
                let payloads = variants.iter().map(|variant| {
                    (*payload_offset, variant.payload.map_or(Shape::Void, |payload| self.shape(payload)))
                });
                [(0, Shape::Scalar(*tag))].into_iter().chain(payloads).collect()
            }
        };
        let start = self.parts.len() as u32;
        self.parts.extend(parts);
        let index = self.aggregates.len() as u32;
        self.aggregates.push(AggregateLayout {
            align: layout.align,
            parts: [start, self.parts.len() as u32],
            size: layout.size,
        });
        self.known.insert(declaration_index(declaration), index);
        Shape::Aggregate(index)
    }

    fn conversion(&mut self, from: Type, to: Type) -> Conversion {
        match (to.as_scalar(), from.pointee(self.db)) {
            (Some(scalar), None) if from != to => Conversion::Widen(scalar),
            (_, Some((pointee, _))) if pointee == to => Conversion::Pointee(self.shape(pointee)),
            _ => Conversion::Same,
        }
    }
}
