//! The lowering's input: one function's checked body with its types resolved to shapes and layouts, flat arrays the
//! lowering reads and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::signatures::prelude_operator_read;
use super::{CheckedBody, Db, Implementation, SignatureKind, Type, TypeKey, path_within, scope_path, type_symbol};
use crate::database::{self as queries, Declaration, declaration_index, declaration_name, name_text};
use crate::lang::Scalar;
use crate::layout::{LayoutKind, declarations_held, type_layout};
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

/// What the lowering reads for one function, position-free: its stable symbol, the shapes of its result and of each
/// expression, place and local, its checked body, each callee by the body's callee index, and the layout of every
/// aggregate it touches, one after the aggregates it holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionInput {
    pub symbol: String,
    /// The shapes of the parameters, the first locals; one without bytes is `Void` or `Never` and passes nothing.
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
/// its C symbol, R-057. A function of a body has the symbol of the function that holds it as its scope path, R-065.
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
        return path_within(db, &scope, declaration, name);
    }
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Operator(operator) => {
            let name = operator_name(db, operator.owner, name_text(db, operator.operator));
            path_within(db, &scope, declaration, &name)
        }
        _ => path_within(db, &scope, declaration, name),
    }
}

/// `declaration_path` for a caller that lists a whole file's, whose scope path is at hand: an operator of the prelude
/// is named without the rest of its signature.
pub fn declaration_path_within(db: Db<'_>, scope: &str, declaration: Declaration) -> String {
    let name = declaration_name(db, declaration);
    if !name.is_empty() {
        return path_within(db, scope, declaration, name);
    }
    match prelude_operator_read(db, declaration) {
        Some((owner, operator)) => path_within(db, scope, declaration, &operator_name(db, owner, &operator)),
        None => declaration_path(db, declaration),
    }
}

/// An operator's name after its scope path, `u64.(_ + _)`, and a conversion's, which has no operator, `u64.(_)`.
fn operator_name(db: Db<'_>, owner: Type, operator: &str) -> String {
    let owner = type_symbol(db, owner);
    match operator {
        "" => format!("{owner}.(_)"),
        symbol => format!("{owner}.(_ {symbol} _)"),
    }
}

/// The text every use of a declaration holds: its name, an operator's symbol, or the `(` of a conversion.
pub(crate) fn written_as(db: Db<'_>, declaration: Declaration) -> String {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Operator(operator) => match name_text(db, operator.operator) {
            "" => "(".to_owned(),
            symbol => symbol.to_owned(),
        },
        _ => name_last(declaration_name(db, declaration)).to_owned(),
    }
}

/// A declaration's name without the type a member's starts with, which an alias of the type may stand for: `doubled` of
/// `Counter.doubled`.
pub(crate) fn name_last(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_, last)| last)
}

/// The input of a function whose body checked clean and whose types have a size, `None` for any other declaration, one
/// of a file that did not parse, whose text a recovery may have guessed, one duplicating another, one bound to `_` or
/// within such a one, which nothing can name, R-064, one that calls or holds a declaration whose own signature is an
/// error, reported where it stands, and one that touches the error type among them: a name an imported file that did not
/// parse may have declared is an error without a diagnostic.
pub(crate) fn function_input_build(db: Db<'_>, declaration: Declaration) -> Option<FunctionInput> {
    let mut around = std::iter::successors(Some(declaration), |inner| inner.owner(db));
    let is_unnameable = around.any(|outer| declaration_name(db, outer) == "_");
    // The diagnostics and not the scope's names, so another declaration's new name executes no `function_code`.
    let is_broken = !queries::file_diagnostics(db, declaration.file(db)).is_empty();
    if is_unnameable || is_broken {
        return None;
    }
    // Most declarations of `std/` end here, before what only a function with a body needs is asked.
    let signature = queries::declaration_signature(db, declaration);
    if signature.function().is_none_or(|function| function.implementation != Implementation::Body) {
        return None;
    }
    if !queries::declaration_lowers(db, declaration) {
        return None;
    }
    function_input_of(db, declaration, queries::body_check(db, declaration))
}

/// The input of a function whose body is `body`, the checker's or one a test builds from rows.
pub fn function_input_of(db: Db<'_>, declaration: Declaration, body: Arc<CheckedBody>) -> Option<FunctionInput> {
    let signature = queries::declaration_signature(db, declaration);
    let function = signature.function()?;
    if function.implementation != Implementation::Body || !signature.diagnostics.is_empty() {
        return None;
    }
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
    /// Whether every type met has a size; the declaration of one without reports it, R-198, R-330, and a type that is
    /// an error, reported where it is written or by its file's own syntax errors, has none.
    sized: bool,
}

impl Shapes<'_> {
    /// A type's shape, adding the layout of an aggregate it is, and before it those of the aggregates it holds.
    fn shape(&mut self, written: Type) -> Shape {
        let known = |declaration| self.known.contains_key(&declaration_index(declaration));
        if written.as_named(self.db).is_none_or(known) {
            return self.shape_with_parts(written);
        }
        // The types to add, each above the one that holds it, since a program may nest them deeper than a stack goes.
        let mut open = vec![written];
        while let Some(&next) = open.last() {
            let held = self.aggregates_unknown(next);
            if held.is_empty() {
                open.pop();
                if !open.is_empty() {
                    self.shape_with_parts(next);
                }
            } else {
                open.extend(held.into_iter().rev());
            }
        }
        self.shape_with_parts(written)
    }

    /// The aggregates `written` holds by value whose layouts are not added yet; none of a type without a size.
    fn aggregates_unknown(&self, written: Type) -> Vec<Type> {
        let Some(declaration) = written.as_named(self.db) else { return Vec::new() };
        if self.known.contains_key(&declaration_index(declaration))
            || !matches!(type_layout(self.db, written).kind, LayoutKind::Struct { .. } | LayoutKind::Union { .. })
        {
            return Vec::new();
        }
        let held = declarations_held(self.db, declaration).into_iter();
        held.filter(|held| !self.known.contains_key(&declaration_index(*held)))
            .map(|held| Type::named(self.db, held))
            .filter(|&held| {
                matches!(type_layout(self.db, held).kind, LayoutKind::Struct { .. } | LayoutKind::Union { .. })
            })
            .collect()
    }

    /// `shape` of a type whose aggregates are added, so that asking for a part's goes no deeper.
    fn shape_with_parts(&mut self, written: Type) -> Shape {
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
                offsets
                    .iter()
                    .zip(fields)
                    .map(|(&offset, field)| (offset, self.shape_with_parts(field.field_type)))
                    .collect()
            }
            LayoutKind::Union { tag, payload_offset } => {
                let SignatureKind::Union(variants) = &signature.kind else { return Shape::Void };
                let payloads = variants.iter().map(|variant| {
                    (*payload_offset, variant.payload.map_or(Shape::Void, |payload| self.shape_with_parts(payload)))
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

/// The pairs of `@c_import` declarations the program calls that give one C function two signatures as machine code
/// types them, each number's width and kind and each pointer: the first of the function in the order of
/// `declarations`, the program's, and, after it, every one that differs from it.
pub(crate) fn c_imports_clashing(db: Db<'_>, declarations: &[Declaration]) -> Vec<(Declaration, Declaration)> {
    let called: BTreeSet<u32> = declarations
        .iter()
        .flat_map(|&declaration| queries::body_check(db, declaration).callees.clone())
        .map(declaration_index)
        .collect();
    let register = |written: &Type| {
        let address = written.is_pointer(db) || written.as_function(db).is_some();
        (address, written.as_scalar().map(|scalar| (scalar.is_float(), scalar.bits())))
    };
    let mut first_of = BTreeMap::new();
    let mut clashing = Vec::new();
    for &declaration in declarations.iter().filter(|declaration| called.contains(&declaration_index(**declaration))) {
        let signature = queries::declaration_signature(db, declaration);
        let Some(function) = signature.function() else { continue };
        let Implementation::CImport { symbol, .. } = &function.implementation else { continue };
        let registers: Vec<_> = function.parameters.iter().chain([&function.result]).map(register).collect();
        let (first, first_registers) =
            first_of.entry(name_text(db, *symbol)).or_insert_with(|| (declaration, registers.clone()));
        if *first_registers != registers {
            clashing.push((*first, declaration));
        }
    }
    clashing
}
