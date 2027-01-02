//! The lowering's input: one function's checked body with its types resolved to shapes and layouts, flat arrays the
//! lowering reads and nothing else.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use super::c_interop::is_long_double;
use super::function_values::has_adapter_argument;
use super::function_values::is_adapter_instance;
use super::generics::{Members, environment_parameter, instance_function, members_of};
use super::operators::{is_operator_name, operator_form, operator_key, operator_word};
use super::signatures::{name_written, prelude_operator_read};
use super::tail_calls::self_tail_calls_find;
use super::{
    CheckedBody, Db, Expression, FunctionSignature, Implementation, Owner, SYMBOL_BYTES, SampledTexture, ShaderMark,
    ShaderSignature, ShaderStage, Signature, SignatureKind, Statement, Type, TypeKey, TypeList, constant_type,
    file_broken, file_is_std, is_constant, is_named_constant, is_written_constant, path_within, path_write,
    prelude_find, scope_path, texture_of, type_symbol,
};
use crate::constant::{ConstantData, NamedKind};
use crate::database::{
    self as queries, Declaration, Instance, SourceFile, declaration_index, declaration_name, name_text,
};
use crate::lang::{Lanes, Scalar};
use crate::layout::{LayoutKind, type_layout, types_held};
use crate::query::Target;
use harness::log::Level;

/// How the lowering lays out a type, the checker's answer so the lowering reads no type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// No bytes: `void`.
    Void,
    /// No value either: `noreturn`, R-060, after which nothing runs.
    Never,
    Scalar(Scalar),
    /// A vector, R-045; a matrix is an aggregate of its columns.
    Vector(Lanes),
    /// A pointer, a function value, or a `?*T`, whose `none` is the null address, R-254.
    Pointer,
    /// A struct or union by its index in `FunctionInput::aggregates`.
    Aggregate(u32),
}
const _: () = assert!(size_of::<Shape>() == 8);

/// An aggregate's size and alignment and its parts, a range of `FunctionInput::parts`: a struct's fields in declaration
/// order, or a union's tag and then each variant's payload, all at the payload area's offset, a variant without one of
/// the shape `Void`. `element` is what a `meta.storage` repeats from its start, an index of `FunctionInput::parts`;
/// `ELEMENT_SHARED` for a C union, `ELEMENT_LONG_DOUBLE` for a `c_longdouble` and `ELEMENT_NONE` for another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AggregateLayout {
    pub align: u32,
    pub element: u32,
    pub parts: [u32; 2],
    pub size: u64,
}
const _: () = assert!(size_of::<AggregateLayout>() == 24);

/// A `?T` over a type that declares a niche, R-330, by its index in `FunctionInput::aggregates`. Its parts are a
/// union's, all at offset 0: the first, a scalar, holds `bits` where the value is `none`, variant 1, and any other bits
/// where it is `some`, variant 0, whose payload they begin. Nothing else tells the two apart, so `some` writes no tag.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NicheLayout {
    pub aggregate: u32,
    pub bits: u128,
}
const _: () = assert!(size_of::<NicheLayout>() == 32);

/// The element of an aggregate that is no storage.
pub const ELEMENT_NONE: u32 = u32::MAX;
/// That of a C union, R-227, whose parts, its members, share their bytes from its start.
pub const ELEMENT_SHARED: u32 = u32::MAX - 1;
/// That of C's `long double`, R-304, whose bytes only C reads.
pub const ELEMENT_LONG_DOUBLE: u32 = u32::MAX - 2;

impl AggregateLayout {
    pub fn is_c_union(&self) -> bool {
        self.element == ELEMENT_SHARED
    }

    pub fn is_long_double(&self) -> bool {
        self.element == ELEMENT_LONG_DOUBLE
    }
}

/// A function a body names: its symbol, a range of `FunctionInput::text`, how it is called, and the shape
/// of its result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CalleeInput {
    pub symbol: [u32; 2],
    pub convention: Convention,
    pub result: Shape,
}
const _: () = assert!(size_of::<CalleeInput>() == 24);

/// How a callee is called. `C` is the C calling convention, R-057, and `CVariadic` that of a variadic function, whose
/// own parameters take the first `parameters` arguments.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Convention {
    Nya,
    C,
    CVariadic { parameters: u32 },
}

/// What code turns an expression's value into the one its place wants, `CheckedBody::converted`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Conversion {
    /// None: the types are one, or a `*mut T` passes as a `*T`.
    Same,
    /// A pointer read as its pointee, of this shape, R-283.
    Pointee(Shape),
    /// A number widened to this scalar, R-031.
    Widen(Scalar),
    /// A tuple whose parts convert one by one, each from its shape to the one at its place in this aggregate, R-279.
    Parts(u32),
}
const _: () = assert!(size_of::<Conversion>() == 8);

/// What the lowering reads for one function, position-free: its stable symbol, the shapes of its result and of each
/// expression, place and local, its checked body, each callee by the body's callee index, and the layout of every
/// aggregate it touches, one after the aggregates it holds. For R-390 it lists in order `self_tail_calls`, the calls of
/// the function itself in a `return` that take its frame where no `defer` waits. `niches` lists the aggregates that are a
/// `?T` over a niche, in their order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionInput {
    pub symbol: String,
    pub pointer_bytes: u32,
    /// The shapes of the parameters, the first locals; one without bytes is `Void` or `Never` and passes nothing.
    pub parameters: Vec<Shape>,
    /// Whether the first parameter is the address of the environment of a literal with captures, which a call passes
    /// beside its arguments, R-053.
    pub takes_environment: bool,
    pub result: Shape,
    pub body: Arc<CheckedBody>,
    /// Each expression's shape before its conversion, at its index in the body.
    pub shapes: Vec<Shape>,
    pub conversions: Vec<Conversion>,
    /// Each place's shape, at its index in the body.
    pub places: Vec<Shape>,
    /// The shape of what each pattern matches, at its index in the body.
    pub patterns: Vec<Shape>,
    /// Each local's shape, at its index in the body.
    pub locals: Vec<Shape>,
    /// The shape of what each `Element` and `Dangling` row's pointer points to, by its expression, in order.
    pub pointees: Vec<(u32, Shape)>,
    pub callees: Vec<CalleeInput>,
    pub self_tail_calls: Vec<u32>,
    /// The value of each callee that is a constant, by its index among them, in order; `None` of one whose value the
    /// compiler writes, which the code names by its symbol as it does a function. Empty in the interpreter's input,
    /// which asks for a constant's value where it reads it.
    pub constants: Vec<(u32, Option<Arc<ConstantData>>)>,
    /// The input of each callee the lowering puts in the place of its call, R-121, as `constants` holds theirs.
    pub inlined: Vec<(u32, Arc<FunctionInput>)>,
    pub aggregates: Vec<AggregateLayout>,
    /// Each part's offset and shape, one aggregate's after another.
    pub parts: Vec<(u64, Shape)>,
    pub niches: Vec<NicheLayout>,
    /// The callees' symbols, one after another; empty in the interpreter's input, as `symbol` is, since it calls a
    /// function by its instance.
    pub text: String,
}

impl FunctionInput {
    pub fn callee_symbol(&self, callee: &CalleeInput) -> &str {
        &self.text[callee.symbol[0] as usize..callee.symbol[1] as usize]
    }

    /// The value of the constant that is the callee at this index, `None` of one that the code names by its symbol.
    pub fn constant(&self, callee: u32) -> Option<&ConstantData> {
        match self.constants.binary_search_by_key(&callee, |&(index, _)| index) {
            Ok(at) => self.constants[at].1.as_deref(),
            Err(_) => panic!("a lowered function has the value of every constant it names"),
        }
    }

    /// The arguments of an expression that is one of `self_tail_calls`.
    pub fn self_tail_call_arguments(&self, expression: u32) -> Option<[u32; 2]> {
        self.self_tail_calls.binary_search(&expression).ok()?;
        let Expression::Call { arguments, .. } = self.body.expressions[expression as usize] else {
            panic!("only a call takes its caller's frame")
        };
        Some(arguments)
    }

    /// The input of the callee at this index where its body stands in the place of its call.
    pub fn inlined_callee(&self, callee: u32) -> Option<&FunctionInput> {
        let at = self.inlined.binary_search_by_key(&callee, |&(index, _)| index).ok()?;
        Some(&self.inlined[at].1)
    }

    /// The shape of what an `Element` or `Dangling` row's pointer points to.
    pub fn pointee(&self, expression: u32) -> Shape {
        match self.pointees.binary_search_by_key(&expression, |&(row, _)| row) {
            Ok(at) => self.pointees[at].1,
            Err(_) => panic!("only a row that makes a pointer has its pointee's shape"),
        }
    }

    pub fn aggregate_parts(&self, layout: &AggregateLayout) -> &[(u64, Shape)] {
        &self.parts[layout.parts[0] as usize..layout.parts[1] as usize]
    }

    /// The bits that are `none` of an aggregate that is a `?T` over a niche, `None` for any other.
    pub fn niche(&self, aggregate: u32) -> Option<u128> {
        let at = self.niches.binary_search_by_key(&aggregate, |niche| niche.aggregate).ok()?;
        Some(self.niches[at].bits)
    }

    /// The shape of a storage's elements, `None` for another aggregate.
    pub fn storage_element(&self, layout: &AggregateLayout) -> Option<Shape> {
        let &(_, element) = self.parts.get(layout.element as usize)?;
        Some(element)
    }
}

/// The function's stable symbol, R-025: `<scope path>.<name>(<parameter types>) -> <result type>`, a C function's
/// its C symbol, R-057. A function of a body has the symbol of the function that holds it as its scope path, R-065, and
/// an instance names its compile time arguments after its name.
pub fn function_symbol(db: Db<'_>, declaration: Declaration) -> String {
    instance_symbol(db, Instance::of(db, declaration))
}

pub fn instance_symbol(db: Db<'_>, instance: Instance) -> String {
    instance_symbol_within(db, &scope_path(db, instance.declaration(db).file(db)), instance)
}

/// Adds to `text` the symbol of what a value refers to, a function or a named constant, and says which it is.
pub(crate) fn named_symbol_write(db: Db<'_>, named: Instance, text: &mut String) -> NamedKind {
    let declaration = named.declaration(db);
    instance_symbol_write(db, &scope_path(db, declaration.file(db)), named, text);
    if is_named_constant(db, declaration) { NamedKind::Constant } else { NamedKind::Function }
}

fn instance_symbol_within(db: Db<'_>, scope: &str, instance: Instance) -> String {
    let mut symbol = String::with_capacity(SYMBOL_BYTES);
    instance_symbol_write(db, scope, instance, &mut symbol);
    symbol
}

/// Adds `instance_symbol` to `text`, for a caller that has the scope path of the declaration's file at hand.
pub(crate) fn instance_symbol_write(db: Db<'_>, scope: &str, instance: Instance, text: &mut String) {
    let declaration = instance.declaration(db);
    let signature = queries::declaration_signature(db, declaration);
    let implementation = signature.function().map(|function| &function.implementation);
    if let Some(Implementation::CImport { symbol, .. }) = implementation
        && !has_adapter_argument(&signature, instance.arguments(db))
    {
        text.push_str(name_text(db, *symbol));
        return;
    }
    let name = declaration_name(db, declaration);
    if name.is_empty() || is_attached_elsewhere(db, declaration) {
        text.push_str(&signature_path(db, scope, declaration));
    } else {
        path_write(db, scope, declaration, name, text);
    }
    let arguments = instance.arguments(db);
    if !arguments.is_empty() {
        text.push('[');
        types_write(db, arguments.iter().copied(), text);
        text.push(']');
    }
    let Some(function) = signature.function() else { return };
    let given = |written: &Type| written.substitute(db, arguments);
    // The name's arguments say which function a `$` parameter has, so the parameter is written as its type.
    text.push('(');
    types_write(db, function.parameters.iter().map(|parameter| given(parameter).at_run_time(db)), text);
    text.push_str(") -> ");
    types_write(db, std::iter::once(given(&function.result)), text);
}

/// The symbols of types, one after another.
fn types_write<Types>(db: Db<'_>, types: Types, text: &mut String)
where
    Types: Iterator<Item = Type>,
{
    for (index, written) in types.enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        match written.as_scalar() {
            Some(scalar) => text.push_str(scalar.name()),
            None => text.push_str(&type_symbol(db, written)),
        }
    }
}

/// A declaration's symbol up to its parameter types, `<scope path>.<name>`, an operator's signature alone read for the
/// type its name holds.
pub fn declaration_path(db: Db<'_>, declaration: Declaration) -> String {
    declaration_path_whole(db, &scope_path(db, declaration.file(db)), declaration)
}

fn declaration_path_whole(db: Db<'_>, scope: &str, declaration: Declaration) -> String {
    let name = declaration_name(db, declaration);
    if !name.is_empty() && !is_attached_elsewhere(db, declaration) {
        return path_within(db, scope, declaration, name);
    }
    signature_path(db, scope, declaration)
}

/// `declaration_path` for a caller that lists a whole file's, whose scope path is at hand: an operator of the prelude
/// is named without the rest of its signature.
pub fn declaration_path_within(db: Db<'_>, scope: &str, declaration: Declaration) -> String {
    let name = declaration_name(db, declaration);
    if !name.is_empty() && !is_attached_elsewhere(db, declaration) {
        return path_within(db, scope, declaration, name);
    }
    match prelude_operator_read(db, declaration) {
        Some((owner, operator)) => {
            path_within(db, scope, declaration, &operator_name(&type_symbol(db, owner), &operator))
        }
        None => signature_path(db, scope, declaration),
    }
}

/// The path of a declaration whose signature alone tells its name. One that waits for a later phase is named as it is
/// written, so that a list of names holds it and all the others.
fn signature_path(db: Db<'_>, scope: &str, declaration: Declaration) -> String {
    let Ok(signature) = queries::signature_kept(db, declaration) else {
        return path_within(db, scope, declaration, &name_written(db, declaration));
    };
    match &signature.kind {
        SignatureKind::Attached(attached) => {
            let owner = match attached.owner {
                Owner::Free => String::new(),
                Owner::Scalar(scalar) => format!("{scalar}."),
                // The scope before it is the owner's own, unless another scope attached the function.
                Owner::Declared(owner) if owner.file(db) == declaration.file(db) => {
                    format!("{}.", declaration_name(db, owner))
                }
                Owner::Declared(owner) => format!("{}.", type_symbol(db, Type::named(db, owner))),
            };
            let name = name_text(db, attached.name);
            let name = if is_operator_name(name) { operator_form(name) } else { name.to_owned() };
            path_within(db, scope, declaration, &format!("{owner}{name}"))
        }
        SignatureKind::Operator(operator) => {
            // As above, the scope before it is the owner's own.
            let owner = match operator.owner.as_declared(db) {
                Some((owner, arguments)) if owner.file(db) == declaration.file(db) && arguments == TypeList::EMPTY => {
                    declaration_name(db, owner).to_owned()
                }
                _ => type_symbol(db, operator.owner),
            };
            let name = operator_name(&owner, name_text(db, operator.operator));
            path_within(db, scope, declaration, &name)
        }
        _ => path_within(db, scope, declaration, declaration_name(db, declaration)),
    }
}

/// An operator's name after its scope path, `u64.(_ + _)`, and a conversion's, which has no operator, `u64.(_)`.
fn operator_name(owner: &str, operator: &str) -> String {
    match operator {
        "" => format!("{owner}.(_)"),
        symbol => format!("{owner}.{}", operator_form(&operator_key(symbol))),
    }
}

/// The text every use of a declaration holds: its name, an operator's symbol, or the `(` of a conversion.
pub(crate) fn written_as(db: Db<'_>, declaration: Declaration) -> String {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Operator(operator) => match name_text(db, operator.operator) {
            "" => "(".to_owned(),
            symbol => operator_word(&operator_key(symbol)).to_owned(),
        },
        SignatureKind::Attached(attached) if is_operator_name(name_text(db, attached.name)) => {
            operator_word(name_text(db, attached.name)).to_owned()
        }
        _ => name_last(declaration_name(db, declaration)).to_owned(),
    }
}

/// A declaration's name without the type a member's starts with, which an alias of the type may stand for: `doubled` of
/// `Counter.doubled`.
pub(crate) fn name_last(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_, last)| last)
}

/// Whether a member's name starts with a type of another scope, which may stand there under any name.
fn is_attached_elsewhere(db: Db<'_>, declaration: Declaration) -> bool {
    if !declaration_name(db, declaration).contains('.') {
        return false;
    }
    // One that waits for a later phase is named as it is written.
    let Ok(signature) = queries::signature_kept(db, declaration) else {
        return false;
    };
    let SignatureKind::Attached(attached) = &signature.kind else { return false };
    matches!(attached.owner, Owner::Declared(owner) if owner.file(db) != declaration.file(db))
}

/// The file of the type that a declaration of another scope is attached to, whose scope path its own holds.
pub(crate) fn attached_scope(db: Db<'_>, declaration: Declaration) -> Option<SourceFile> {
    // An operator has no name of its own, and those of the prelude are for its own types.
    let name = declaration_name(db, declaration);
    if !(name.is_empty() || name.contains('.')) || prelude_find(db) == Some(declaration.file(db)) {
        return None;
    }
    let signature = queries::signature_kept(db, declaration).ok()?;
    let owner = if let SignatureKind::Attached(attached) = &signature.kind {
        let Owner::Declared(owner) = attached.owner else { return None };
        owner
    } else {
        let SignatureKind::Operator(operator) = &signature.kind else { return None };
        operator.owner.as_declared(db)?.0
    };
    let file = owner.file(db);
    (file != declaration.file(db)).then_some(file)
}

/// Why a function has no input, so that whoever expected one can ask whether the reason is reported.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputMissing {
    /// It is none that lowers: one without a body of its own, a constant, a template without its arguments, one that
    /// nothing can name, one that duplicates another, one whose own signature is in error, or one of a file that did not
    /// parse.
    NotLowered,
    /// The signature of a declaration that it calls or holds by value is in error, or its own body is.
    InError(Declaration),
    /// A type that it holds is too large or holds itself.
    Size(Type),
    /// It touches the error type, and nothing that it names is in error.
    ErrorType,
    /// A constant that it reads has no value.
    Constant(Declaration),
    /// A function whose body stands in the place of its call has no input. `input_missing` gives that one's reason in
    /// its place.
    Inlined(Instance),
}

/// The input of a function or a constant whose body checked clean and whose types have a size, `None` for any other
/// declaration, one of a file that did not parse, whose text a recovery may have guessed, one duplicating another, one
/// bound to `_` or within such a one, which nothing can name, R-064, one that calls or holds a declaration whose own
/// signature is an error, reported where it stands, and one that touches the error type among them: a name an imported
/// file that did not parse may have declared is an error without a diagnostic. An adapter, which no file writes, always
/// has one. The input names no symbol, which the interpreter reads none of.
pub(crate) fn function_input_build(db: Db<'_>, instance: Instance) -> Option<FunctionInput> {
    input_build(db, instance, &mut Shapes::new(db)).ok()
}

/// `function_input_build` over `shapes`, which keep which type each aggregate is; the layouts move to the input.
fn input_build(db: Db<'_>, instance: Instance, shapes: &mut Shapes<'_>) -> Result<FunctionInput, InputMissing> {
    if !instance_has_input(db, instance) {
        return Err(InputMissing::NotLowered);
    }
    function_shape(db, instance, queries::body_check(db, instance), shapes)
}

/// An adapter has one though the declaration it calls has none, an `@extern` function or an intrinsic.
fn instance_has_input(db: Db<'_>, instance: Instance) -> bool {
    is_adapter_instance(db, instance) || declaration_has_input(db, instance.declaration(db))
}

/// Whether a declaration is a function or a constant that something can name and whose signature is no error, which is
/// all of `function_input_build`'s conditions but those on the body.
fn declaration_has_input(db: Db<'_>, declaration: Declaration) -> bool {
    let mut around = std::iter::successors(Some(declaration), |inner| inner.owner(db));
    let is_unnameable = around.any(|outer| declaration_name(db, outer) == "_");
    // The file's diagnostics and not its scope's names, so another declaration's new name executes no `function_code`.
    // The signature of a declaration that did not parse is not asked for: a recovery may have guessed it.
    if is_unnameable || file_broken(db, declaration.file(db)) {
        return false;
    }
    // Most declarations of `std/` end here, before what only a body needs is asked.
    let signature = queries::declaration_signature(db, declaration);
    let is_written = signature.function().is_some_and(|function| function.implementation == Implementation::Body);
    (is_written || is_constant(db, declaration))
        && signature.diagnostics.is_empty()
        && queries::declaration_lowers(db, declaration)
}

/// The input of a function that code is generated for, without the arms that never run, R-197, and with the values of
/// the constants it names; `None` also for a constant, whose own body only the interpreter runs, and when one it names
/// has no value, which is reported there.
pub(crate) fn function_input_lowered(db: Db<'_>, instance: Instance) -> Option<FunctionInput> {
    input_lowered_within(db, instance, &mut Vec::new()).ok()
}

/// Why `function_input_lowered` gives a function no input, `None` for one that has one. Asked only once it is missing,
/// so the error type's origin is looked for here alone, and so is what a function whose body stands in the place of its
/// call lacks.
pub(crate) fn input_missing(db: Db<'_>, instance: Instance) -> Option<InputMissing> {
    let mut asked = instance;
    let mut around = Vec::new();
    loop {
        match input_lowered_within(db, asked, &mut around).err()? {
            InputMissing::Inlined(callee) => {
                around.push(callee);
                asked = callee;
            }
            InputMissing::ErrorType => {
                let origin = error_origin(db, asked.declaration(db));
                return Some(origin.map_or(InputMissing::ErrorType, InputMissing::InError));
            }
            missing => return Some(missing),
        }
    }
}

/// The declaration in error that gives the error type to one that says nothing itself: the first one named, by the
/// declaration or by what it names in turn, whose signature reports an error. One in error without a word is followed as
/// any other. A function is followed only where its own parameters or its result have the error type, since what its
/// body names gives its callers nothing.
pub(crate) fn error_origin(db: Db<'_>, declaration: Declaration) -> Option<Declaration> {
    let mut met = BTreeSet::from([declaration_index(declaration)]);
    let mut open = VecDeque::from([declaration]);
    while let Some(naming) = open.pop_front() {
        for name in &queries::declaration_names(db, naming).names {
            let named = match name.target {
                Target::Declaration(named) => named,
                Target::Field { owner, .. } => owner,
                Target::Local { .. } | Target::Scope(_) => continue,
            };
            if !met.insert(declaration_index(named)) {
                continue;
            }
            let signature = queries::declaration_signature(db, named);
            if !signature.diagnostics.is_empty() {
                return Some(named);
            }
            let gives_error = signature.function().is_none_or(|function| {
                function.result.is_error() || function.parameters.iter().any(|parameter| parameter.is_error())
            });
            if gives_error {
                open.push_back(named);
            }
        }
    }
    None
}

/// Why what uses a declaration has no input, `None` where the declaration's signature is no error. One in error without
/// a word has the error type from another, which `error_origin` looks for.
fn signature_missing(declaration: Declaration, signature: &Signature) -> Option<InputMissing> {
    if !signature.diagnostics.is_empty() {
        return Some(InputMissing::InError(declaration));
    }
    (signature.kind == SignatureKind::Error).then_some(InputMissing::ErrorType)
}

/// `function_input_lowered` of a function whose body stands within the calls of `around`, outermost first, none for
/// one with code of its own.
fn input_lowered_within(
    db: Db<'_>,
    instance: Instance,
    around: &mut Vec<Instance>,
) -> Result<FunctionInput, InputMissing> {
    let declaration = instance.declaration(db);
    if !instance_has_input(db, instance) || is_constant(db, declaration) {
        return Err(InputMissing::NotLowered);
    }
    let mut input = function_shape(db, instance, queries::live_body(db, instance), &mut Shapes::new(db))?;
    let body = Arc::clone(&input.body);
    for (index, &callee) in body.callees.iter().enumerate() {
        if is_constant(db, callee.declaration(db)) {
            let data = queries::constant_data(db, callee).ok_or(InputMissing::Constant(callee.declaration(db)))?;
            let is_named = is_written_constant(db, callee.declaration(db));
            input.constants.push((index as u32, (!is_named).then_some(data)));
        } else if !around.is_empty() {
            if around.contains(&callee) || !is_inlined_within(db, callee) {
                continue;
            }
            around.push(callee);
            let inlined = input_lowered_within(db, callee, around);
            around.pop();
            input.inlined.push((index as u32, Arc::new(inlined.map_err(|_| InputMissing::Inlined(callee))?)));
        } else if queries::is_index_trapping(db, callee) && !file_is_std(db, declaration.file(db)) {
            let inlined = queries::index_input(db, callee);
            input.inlined.push((index as u32, inlined.ok_or(InputMissing::Inlined(callee))?));
        }
    }
    symbols_name(db, instance, &mut input);
    Ok(input)
}

/// A function whose code its body gives, or a constant, whose body has no parameters and its value as its result.
fn instance_signature(db: Db<'_>, instance: Instance) -> Option<FunctionSignature> {
    match constant_type(db, instance) {
        Some(result) => Some(FunctionSignature {
            names: Vec::new(),
            parameters: Vec::new(),
            result,
            implementation: Implementation::Body,
        }),
        None => instance_function(db, instance),
    }
}

/// The input of a function or a constant whose body is `body`, the checker's or one a test builds from rows.
pub fn function_input_of(db: Db<'_>, instance: Instance, body: Arc<CheckedBody>) -> Option<FunctionInput> {
    let mut input = function_shape(db, instance, body, &mut Shapes::new(db)).ok()?;
    symbols_name(db, instance, &mut input);
    Some(input)
}

/// Writes the stable symbols of the function and of its callees.
fn symbols_name(db: Db<'_>, instance: Instance, input: &mut FunctionInput) {
    let own_file = instance.declaration(db).file(db);
    let own_scope = scope_path(db, own_file);
    input.symbol = instance_symbol_within(db, &own_scope, instance);
    for (row, &callee) in input.callees.iter_mut().zip(&input.body.callees) {
        let start = input.text.len() as u32;
        // Most of what a function names stands in its own file.
        let symbol = match callee.declaration(db).file(db) == own_file {
            true => instance_symbol_within(db, &own_scope, callee),
            false => instance_symbol(db, callee),
        };
        input.text.push_str(&symbol);
        row.symbol = [start, input.text.len() as u32];
    }
    harness::log!(Level::Debug, "check.input", text = &input.symbol);
}

fn convention_of(function: &FunctionSignature) -> Convention {
    match function.implementation {
        Implementation::CImport { is_variadic: false, .. } => Convention::C,
        Implementation::CImport { is_variadic: true, .. } => {
            let parameters = u32::try_from(function.parameters.len()).expect("a function has under 2^32 parameters");
            Convention::CVariadic { parameters }
        }
        Implementation::Body | Implementation::Intrinsic(_) | Implementation::Requirement | Implementation::Missing => {
            Convention::Nya
        }
    }
}

/// The input without its symbols, over `shapes`, whose layouts move to it.
fn function_shape(
    db: Db<'_>,
    instance: Instance,
    body: Arc<CheckedBody>,
    shapes: &mut Shapes<'_>,
) -> Result<FunctionInput, InputMissing> {
    let signature = queries::declaration_signature(db, instance.declaration(db));
    if signature.parameters.len() != instance.arguments(db).len() && !is_adapter_instance(db, instance) {
        return Err(InputMissing::NotLowered);
    }
    let function = instance_signature(db, instance).ok_or(InputMissing::NotLowered)?;
    if function.implementation != Implementation::Body || !signature.diagnostics.is_empty() {
        return Err(InputMissing::NotLowered);
    }
    if !body.diagnostics.is_empty() {
        return Err(InputMissing::InError(instance.declaration(db)));
    }
    if !body.is_clean() {
        return Err(InputMissing::ErrorType);
    }
    let mut callees = Vec::with_capacity(body.callees.len());
    for &callee in &body.callees {
        let callee_signature = queries::declaration_signature(db, callee.declaration(db));
        if let Some(missing) = signature_missing(callee.declaration(db), &callee_signature) {
            return Err(missing);
        }
        let callee_function = instance_signature(db, callee).ok_or(InputMissing::ErrorType)?;
        if callee_function.parameters.iter().any(|written| written.is_error()) {
            return Err(InputMissing::ErrorType);
        }
        callees.push(CalleeInput {
            symbol: [0; 2],
            convention: convention_of(&callee_function),
            result: shapes.shape(callee_function.result),
        });
    }
    let environment = environment_parameter(db, instance);
    let parameters = environment.iter().chain(&function.parameters).map(|&passed| shapes.shape(passed)).collect();
    let result = shapes.shape(function.result);
    let conversions = body.types.iter().zip(&body.converted).map(|(&from, &to)| shapes.conversion(from, to)).collect();
    let expressions = body.types.iter().map(|&written| shapes.shape(written)).collect();
    let places = body.place_types.iter().map(|&written| shapes.shape(written)).collect();
    let patterns = body.pattern_types.iter().map(|&written| shapes.shape(written)).collect();
    let locals = body.locals.iter().map(|local| shapes.shape(local.local_type)).collect();
    let made = body.expressions.iter().zip(&body.types).enumerate();
    let pointees = made
        .filter(|(_, (row, _))| matches!(row, Expression::Element { .. } | Expression::Dangling))
        .filter_map(|(index, (_, written))| Some((index as u32, shapes.shape(written.pointee(db)?.0))))
        .collect();
    if let Some(missing) = shapes.missing {
        return Err(missing);
    }
    harness::counter!("check.inputs", 1);
    Ok(FunctionInput {
        symbol: String::new(),
        pointer_bytes: queries::target(db).pointer_bytes(),
        parameters,
        takes_environment: environment.is_some(),
        result,
        shapes: expressions,
        conversions,
        places,
        patterns,
        locals,
        pointees,
        callees,
        self_tail_calls: self_tail_calls_find(&body, instance),
        constants: Vec::new(),
        inlined: Vec::new(),
        aggregates: std::mem::take(&mut shapes.aggregates),
        parts: std::mem::take(&mut shapes.parts),
        niches: std::mem::take(&mut shapes.niches),
        text: String::new(),
        body,
    })
}

/// `index_input`'s body: the input of an index operator of `std` that stands in the place of its call.
pub(crate) fn index_input_build(db: Db<'_>, operator: Instance) -> Option<FunctionInput> {
    input_lowered_within(db, operator, &mut vec![operator]).ok()
}

/// `is_index_trapping`'s body: whether a function is `(_[_])` or `(_[_] = _)` of a type of `std`, R-278, and reaches a
/// trap. The lowering puts its body in the place of a call from outside `std`, so that the trap names the call, R-121.
pub(crate) fn index_reaches_trap(db: Db<'_>, instance: Instance) -> bool {
    is_index_operator(db, instance.declaration(db)) && trap_is_reached(db, instance, &mut Vec::new())
}

/// Whether a declaration is an attached `(_[_])` or `(_[_] = _)`, R-278.
pub(super) fn is_index_operator(db: Db<'_>, declaration: Declaration) -> bool {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Attached(attached) => matches!(name_text(db, attached.name), "_[_]" | "_[_]=_"),
        _ => false,
    }
}

/// Whether a function called in a body that stands in the place of its call stands so too: one of `std` that reaches a
/// trap, or is one `return`, whose row is shorter than its call.
fn is_inlined_within(db: Db<'_>, callee: Instance) -> bool {
    let is_std = file_is_std(db, callee.declaration(db).file(db));
    is_std && (returns_at_once(db, callee) || trap_is_reached(db, callee, &mut Vec::new()))
}

/// Whether a function's body is one `return`.
fn returns_at_once(db: Db<'_>, instance: Instance) -> bool {
    let signature = queries::declaration_signature(db, instance.declaration(db));
    if !signature.function().is_some_and(|function| function.implementation == Implementation::Body) {
        return false;
    }
    let body = queries::body_check(db, instance);
    body.is_clean() && matches!(body.statements[..], [Statement::Return(_)])
}

/// Whether a function of `std` traps by `meta.trap`, itself or in another of `std` it calls; `asked` holds those asked
/// already.
fn trap_is_reached(db: Db<'_>, instance: Instance, asked: &mut Vec<Instance>) -> bool {
    let declaration = instance.declaration(db);
    let signature = queries::declaration_signature(db, declaration);
    let is_written = signature.function().is_some_and(|function| function.implementation == Implementation::Body);
    if !is_written || asked.contains(&instance) || !file_is_std(db, declaration.file(db)) {
        return false;
    }
    asked.push(instance);
    let body = queries::body_check(db, instance);
    body.is_clean()
        && (body.expressions.iter().any(|row| matches!(row, Expression::Trap { .. }))
            || body.callees.iter().any(|&callee| trap_is_reached(db, callee, asked)))
}

// ------------------------------------------------------------------------------------------------------- shaders

/// What the lowering reads for a `@shader` entry, R-090: the entry and every function it reaches, the entry first, and
/// what the entry's parameters and result stand for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderInput {
    pub name: String,
    pub stage: ShaderStage,
    pub functions: Vec<ShaderFunction>,
    pub parameters: Vec<ShaderParameter>,
    /// The marks of what the entry gives, a field's each, or the one of a scalar or vector.
    pub result: Vec<Option<ShaderMark>>,
}

/// A function of a shader and the names of the structs it touches, which a frame debugger shows, R-094.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderFunction {
    pub instance: Instance,
    pub input: FunctionInput,
    pub structs: Vec<StructNames>,
}
const _: () = assert!(size_of::<ShaderFunction>() == 440);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StructNames {
    /// The struct's index in `FunctionInput::aggregates`.
    pub aggregate: u32,
    pub name: String,
    pub fields: Vec<String>,
}
const _: () = assert!(size_of::<StructNames>() == 56);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderParameter {
    pub name: String,
    pub role: ParameterRole,
}
const _: () = assert!(size_of::<ShaderParameter>() == 48);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ParameterRole {
    /// What the stage reads, with the marks of its fields.
    Input(Vec<Option<ShaderMark>>),
    /// `@gpu.uniform(slot)`, a pointer to a value of the shape.
    Uniform {
        slot: u32,
        value: Shape,
    },
    Sampler {
        slot: u32,
        texture: SampledTexture,
    },
    VertexIndex,
    InstanceIndex,
}

/// The input of an entry that checked, with all it reaches. The error of one that did not is the phase its bodies wait
/// for, `None` where they or its signature have errors.
pub(crate) fn shader_input_build(db: Db<'_>, entry: Declaration) -> Result<ShaderInput, Option<&'static str>> {
    let signature = queries::declaration_signature(db, entry);
    let shader = signature.shader.as_ref().ok_or(None)?;
    let function = signature.function().ok_or(None)?;
    if !signature.diagnostics.is_empty() || !queries::shader_diagnostics(db, entry).is_empty() {
        return Err(None);
    }
    let mut reached = vec![Instance::of(db, entry)];
    let mut functions = Vec::new();
    let mut parameters = Vec::new();
    while let Some(&instance) = reached.get(functions.len()) {
        let mut shapes = Shapes::new(db);
        if functions.is_empty() {
            parameters = parameters_build(shader, function, &mut shapes);
        }
        let mut input =
            input_build(db, instance, &mut shapes).map_err(|_| queries::body_check(db, instance).waits_for)?;
        symbols_name(db, instance, &mut input);
        for &callee in &input.body.callees {
            if !reached.contains(&callee) {
                reached.push(callee);
            }
        }
        functions.push(ShaderFunction { instance, input, structs: shapes.struct_names() });
    }
    Ok(ShaderInput {
        name: declaration_name(db, entry).to_owned(),
        stage: shader.stage,
        functions,
        parameters,
        result: marks_of(db, function.result, shader.result),
    })
}

/// The parameters of an entry, the shapes they bind added to its function's.
fn parameters_build(
    shader: &ShaderSignature,
    function: &FunctionSignature,
    shapes: &mut Shapes<'_>,
) -> Vec<ShaderParameter> {
    let mut parameters = Vec::with_capacity(function.parameters.len());
    for (index, &written) in function.parameters.iter().enumerate() {
        let role = match shader.parameters[index] {
            None => ParameterRole::Input(marks_of(shapes.db, written, None)),
            Some(ShaderMark::Uniform(slot)) => {
                let Some((bound, _)) = written.pointee(shapes.db) else { panic!("a checked uniform is a pointer") };
                ParameterRole::Uniform { slot, value: shapes.shape(bound) }
            }
            Some(ShaderMark::Sampler(slot)) => {
                let Some(texture) = texture_of(shapes.db, written) else { panic!("a checked sampler is a texture") };
                ParameterRole::Sampler { slot, texture }
            }
            Some(ShaderMark::VertexIndex) => ParameterRole::VertexIndex,
            Some(ShaderMark::InstanceIndex) => ParameterRole::InstanceIndex,
            Some(ShaderMark::Position | ShaderMark::Target(_)) => panic!("a checked parameter has no such mark"),
        };
        parameters.push(ShaderParameter { name: name_text(shapes.db, function.names[index]).to_owned(), role });
    }
    parameters
}

/// The marks of a struct's fields, or `own` alone for a scalar or vector.
fn marks_of(db: Db<'_>, written: Type, own: Option<ShaderMark>) -> Vec<Option<ShaderMark>> {
    match members_of(db, written) {
        Members::Fields(fields) => fields.iter().map(|field| field.mark).collect(),
        _ => vec![own],
    }
}

/// The shapes of one function's types and the layouts of the aggregates among them.
struct Shapes<'shapes> {
    db: Db<'shapes>,
    aggregates: Vec<AggregateLayout>,
    parts: Vec<(u64, Shape)>,
    niches: Vec<NicheLayout>,
    /// The shape of each aggregate whose layout is added, of each struct and union of no bytes and of each pointer met,
    /// by its type's index.
    known: BTreeMap<u32, Shape>,
    /// Each aggregate's type and index, in their order.
    structs: Vec<(Type, u32)>,
    /// The first type met that has no size; its declaration reports it, R-198, R-330, and a type that is an error is
    /// reported where it is written or by its file's own syntax errors.
    missing: Option<InputMissing>,
}

impl<'shapes> Shapes<'shapes> {
    fn new(db: Db<'shapes>) -> Self {
        Self {
            db,
            aggregates: Vec::new(),
            parts: Vec::new(),
            niches: Vec::new(),
            known: BTreeMap::new(),
            structs: Vec::new(),
            missing: None,
        }
    }

    /// A type's shape, adding the layout of an aggregate it is, and before it those of the aggregates it holds.
    fn shape(&mut self, written: Type) -> Shape {
        // Most rows have a type an earlier one had.
        if let Some(&shape) = self.known.get(&written.index()) {
            return shape;
        }
        if let Some(scalar) = written.as_scalar() {
            return Shape::Scalar(scalar);
        }
        // A storage names its element's layout, so the innermost element's are added first.
        let mut element = written;
        let mut key = written.key(self.db);
        while let TypeKey::Storage { element: inner, .. } = key {
            element = *inner;
            key = element.key(self.db);
        }
        if element != written {
            self.shape(element);
            return self.shape_with_parts(written);
        }
        let is_aggregate = matches!(
            key,
            TypeKey::Named(_)
                | TypeKey::Instance { .. }
                | TypeKey::Tuple(_)
                | TypeKey::Union(_)
                | TypeKey::KnownFunction(_)
        );
        if !is_aggregate {
            return self.shape_with_parts(written);
        }
        // The types to add, each above the one that holds it, since a program may nest them deeper than a stack goes.
        let mut open = vec![written];
        while let Some(&next) = open.last() {
            let held = self.aggregates_unknown(next);
            if held.is_empty() {
                open.pop();
                self.shape_with_parts(next);
                // A type without a size gets no layout, so what holds it would ask for it again and again.
                if self.missing.is_some() {
                    return Shape::Void;
                }
            } else {
                open.extend(held.into_iter().rev());
            }
        }
        self.shape_with_parts(written)
    }

    /// The aggregates `written` holds by value whose layouts are not added yet; none of a type without a size.
    fn aggregates_unknown(&self, written: Type) -> Vec<Type> {
        let is_unknown = |found: Type| {
            !self.known.contains_key(&found.index())
                && matches!(
                    type_layout(self.db, found).kind,
                    LayoutKind::Struct { .. }
                        | LayoutKind::Union { .. }
                        | LayoutKind::Niche { .. }
                        | LayoutKind::Overlaid
                )
        };
        if !is_unknown(written) {
            return Vec::new();
        }
        types_held(self.db, written).into_iter().filter(|&held| is_unknown(held)).collect()
    }

    /// `shape` of a type whose aggregates are added, so that asking for a part's goes no deeper.
    fn shape_with_parts(&mut self, written: Type) -> Shape {
        if let Some(scalar) = written.as_scalar() {
            return Shape::Scalar(scalar);
        }
        if written.is_error() {
            self.missing.get_or_insert(InputMissing::ErrorType);
            return Shape::Void;
        }
        if let Some(&shape) = self.known.get(&written.index()) {
            return shape;
        }
        match *written.key(self.db) {
            TypeKey::Pointer { .. } | TypeKey::CFunction(_) => {
                self.known.insert(written.index(), Shape::Pointer);
                return Shape::Pointer;
            }
            TypeKey::Named(declaration) | TypeKey::Instance { declaration, .. } => {
                let signature = queries::declaration_signature(self.db, declaration);
                if let Some(missing) = signature_missing(declaration, &signature) {
                    self.missing.get_or_insert(missing);
                    return Shape::Void;
                }
            }
            _ => {}
        }
        let layout = type_layout(self.db, written);
        let mut element_shape = None;
        let parts: Vec<(u64, Shape)> = match &layout.kind {
            LayoutKind::Never => return Shape::Never,
            LayoutKind::Cyclic | LayoutKind::TooLarge => {
                self.missing.get_or_insert(InputMissing::Size(written));
                return Shape::Void;
            }
            LayoutKind::Empty => return Shape::Void,
            LayoutKind::Scalar(scalar) => return Shape::Scalar(*scalar),
            LayoutKind::Pointer => return Shape::Pointer,
            LayoutKind::Function => {
                let pointer_bytes = u64::from(queries::target(self.db).pointer_bytes());
                vec![(0, Shape::Pointer), (pointer_bytes, Shape::Pointer)]
            }
            LayoutKind::Lanes(lanes) if !lanes.is_matrix() => return Shape::Vector(*lanes),
            LayoutKind::Lanes(lanes) => {
                let columns = 0..u64::from(lanes.columns);
                columns.map(|column| (column * u64::from(lanes.bytes()), Shape::Vector(lanes.column()))).collect()
            }
            LayoutKind::Overlaid => {
                let Members::Overlaid(members) = members_of(self.db, written) else { return Shape::Void };
                members.iter().map(|member| (0, self.shape_with_parts(member.field_type))).collect()
            }
            // Its elements are reached by `meta.element`, never as parts.
            LayoutKind::Storage => {
                let TypeKey::Storage { element, .. } = *written.key(self.db) else { return Shape::Void };
                element_shape = Some(self.shape_with_parts(element));
                Vec::new()
            }
            LayoutKind::Struct { offsets } => {
                let Members::Fields(fields) = members_of(self.db, written) else { return Shape::Void };
                offsets
                    .iter()
                    .zip(fields)
                    .map(|(&offset, field)| match field.has_room() {
                        true => (offset, self.shape_with_parts(field.field_type)),
                        false => (offset, Shape::Void),
                    })
                    .collect()
            }
            LayoutKind::Union { tag, payload_offset } => self.union_parts(written, *tag, *payload_offset),
            LayoutKind::Niche { tag } => self.union_parts(written, *tag, 0),
        };
        // After its parts are read, one of which may be an error.
        if layout.size == 0 {
            self.known.insert(written.index(), Shape::Void);
            return Shape::Void;
        }
        let start = self.parts.len() as u32;
        self.parts.extend(parts);
        let end = self.parts.len() as u32;
        if let Some(shape) = element_shape {
            self.parts.push((0, shape));
        }
        let element = match layout.kind {
            LayoutKind::Storage => end,
            LayoutKind::Overlaid => ELEMENT_SHARED,
            LayoutKind::Struct { .. } if is_long_double(self.db, written) => ELEMENT_LONG_DOUBLE,
            LayoutKind::Empty
            | LayoutKind::Never
            | LayoutKind::Scalar(_)
            | LayoutKind::Pointer
            | LayoutKind::Function
            | LayoutKind::Struct { .. }
            | LayoutKind::Union { .. }
            | LayoutKind::Niche { .. }
            | LayoutKind::Lanes(_)
            | LayoutKind::Cyclic
            | LayoutKind::TooLarge => ELEMENT_NONE,
        };
        let index = self.aggregates.len() as u32;
        self.aggregates.push(AggregateLayout { align: layout.align, element, parts: [start, end], size: layout.size });
        if matches!(layout.kind, LayoutKind::Niche { .. })
            && let Some(niche) = written.optional_payload(self.db).and_then(|payload| payload.niche(self.db))
        {
            self.niches.push(NicheLayout { aggregate: index, bits: niche.bits });
        }
        self.known.insert(written.index(), Shape::Aggregate(index));
        self.structs.push((written, index));
        Shape::Aggregate(index)
    }

    /// The parts of a union: its tag, then each variant's payload at `payload_offset`.
    fn union_parts(&mut self, written: Type, tag: Scalar, payload_offset: u64) -> Vec<(u64, Shape)> {
        let Members::Variants(variants) = members_of(self.db, written) else { return Vec::new() };
        let payloads = variants.iter().map(|variant| {
            (payload_offset, variant.payload.map_or(Shape::Void, |payload| self.shape_with_parts(payload)))
        });
        [(0, Shape::Scalar(tag))].into_iter().chain(payloads).collect()
    }

    /// Whether converting a tuple's parts only narrows pointers, which emits no code.
    fn is_same_bytes(&self, from: Type, to: Type) -> bool {
        match (from.as_tuple(self.db), to.as_tuple(self.db)) {
            (Some(from), Some(to)) => from.iter().zip(&to).all(|(&from, &to)| self.is_same_bytes(from, to)),
            _ => !from.widens_to(to),
        }
    }

    /// The names of the structs met, in the order of their layouts.
    fn struct_names(&self) -> Vec<StructNames> {
        let mut structs = Vec::new();
        for &(written, aggregate) in &self.structs {
            let Members::Fields(fields) = members_of(self.db, written) else { continue };
            let Some((declaration, _)) = written.as_declared(self.db) else { continue };
            structs.push(StructNames {
                aggregate,
                name: declaration_name(self.db, declaration).to_owned(),
                fields: fields.iter().map(|field| name_text(self.db, field.name).to_owned()).collect(),
            });
        }
        structs
    }

    fn conversion(&mut self, from: Type, to: Type) -> Conversion {
        // Most rows convert nothing, and a `distinct` and its base are the same bytes, R-033.
        if from == to || from.distinct_base(self.db) == Some(to) {
            return Conversion::Same;
        }
        match (to.as_scalar(), from.pointee(self.db)) {
            (Some(scalar), None) if from != to => Conversion::Widen(scalar),
            (_, Some((pointee, _))) if pointee == to => Conversion::Pointee(self.shape(pointee)),
            // A tuple whose conversion changes no byte is the one it converts to.
            _ if from != to && from.as_tuple(self.db).is_some() && !self.is_same_bytes(from, to) => {
                match self.shape(to) {
                    Shape::Aggregate(index) => {
                        self.shape(from);
                        Conversion::Parts(index)
                    }
                    _ => Conversion::Same,
                }
            }
            _ => Conversion::Same,
        }
    }
}

/// An `@c_import` whose C function another import gives another nya type, by the type it gives itself. `signature`
/// holds the parameters and the result with the layouts they need, and no body.
pub struct SharedImport {
    pub declaration: Declaration,
    pub is_variadic: bool,
    pub signature: FunctionInput,
}
const _: () = assert!(size_of::<SharedImport>() == 416);

/// Those of `declarations` that import a C function to which another of them gives another nya type, R-057, the imports
/// of one function side by side and in the order of `place_find`, where each stands in the program.
pub(crate) fn imports_shared<Declarations, PlaceFind, Place>(
    db: Db<'_>,
    declarations: Declarations,
    place_find: PlaceFind,
) -> Vec<SharedImport>
where
    Declarations: Iterator<Item = Declaration>,
    PlaceFind: Fn(Declaration) -> Place,
    Place: Ord,
{
    struct Import<'db> {
        symbol: &'db str,
        declaration: Declaration,
    }

    let mut imports: Vec<Import<'_>> = Vec::new();
    for declaration in declarations {
        let signature = queries::declaration_signature(db, declaration);
        let Some(function) = signature.function() else { continue };
        if let Implementation::CImport { symbol, .. } = &function.implementation {
            imports.push(Import { symbol: name_text(db, *symbol), declaration });
        }
    }
    imports.sort_unstable_by_key(|import| (import.symbol, declaration_index(import.declaration)));
    imports.dedup_by_key(|import| declaration_index(import.declaration));

    let mut shared = Vec::new();
    for of_symbol in imports.chunk_by_mut(|left, right| left.symbol == right.symbol) {
        let first = queries::declaration_signature(db, of_symbol[0].declaration);
        let is_same =
            |import: &Import<'_>| has_same_c_type(&first, &queries::declaration_signature(db, import.declaration));
        if of_symbol.iter().all(is_same) {
            continue;
        }
        of_symbol.sort_by_cached_key(|import| place_find(import.declaration));
        let read = |import: &Import<'_>| shared_import_read(db, import.declaration, import.symbol);
        shared.extend(of_symbol.iter().filter_map(read));
    }
    shared
}

/// Whether two imports have one nya type, which C passes one way.
fn has_same_c_type(left: &Signature, right: &Signature) -> bool {
    let (Some(left), Some(right)) = (left.function(), right.function()) else { return false };
    left.parameters == right.parameters && left.result == right.result && convention_of(left) == convention_of(right)
}

/// `None` for an import of a type in error or without a size, which has its own error.
fn shared_import_read(db: Db<'_>, declaration: Declaration, symbol: &str) -> Option<SharedImport> {
    let signature = queries::declaration_signature(db, declaration);
    let function = signature.function()?;
    let mut shapes = Shapes::new(db);
    let parameters = function.parameters.iter().map(|&parameter| shapes.shape(parameter)).collect();
    let result = shapes.shape(function.result);
    if shapes.missing.is_some() {
        return None;
    }
    let signature = FunctionInput {
        symbol: symbol.to_owned(),
        pointer_bytes: queries::target(db).pointer_bytes(),
        parameters,
        takes_environment: false,
        result,
        body: Arc::default(),
        shapes: Vec::new(),
        conversions: Vec::new(),
        places: Vec::new(),
        patterns: Vec::new(),
        locals: Vec::new(),
        pointees: Vec::new(),
        callees: Vec::new(),
        self_tail_calls: Vec::new(),
        constants: Vec::new(),
        inlined: Vec::new(),
        aggregates: shapes.aggregates,
        parts: shapes.parts,
        niches: shapes.niches,
        text: String::new(),
    };
    let is_variadic = matches!(convention_of(function), Convention::CVariadic { .. });
    Some(SharedImport { declaration, is_variadic, signature })
}
