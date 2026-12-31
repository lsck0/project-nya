//! What crosses between nya and C: the marks `@c_layout`, R-058, `@c_union`, R-227, and `@opaque`, R-133, on a type,
//! which values a C function takes and gives, R-303, and what a body does with C's values: a member of a C union read,
//! a call through a `c_fn`, R-201, and the arguments behind the parameters of a variadic function, R-057. The layouts
//! are `layout.rs`'s, and how C passes a value is clang's to say, `backend/src/c_import.rs`.

use super::generics::{Members, members_of};
use super::signatures::{MarksRead, SignatureReader, string_value};
use super::values::{Refusal, is_cyclic};
use super::{
    BodyChecker, CheckedBody, Db, Expression, FieldSignature, Place, SignatureKind, Type, TypeKey, View, type_name,
};
use crate::database::{self as queries, Declaration, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::{self, CNumber, Lanes, LongDouble, Scalar};
use crate::layout::type_layout;
use crate::syntax::{NodeIndex, NodeKind};

// ------------------------------------------------------------------------------------------------- the marks of a type

impl SignatureReader<'_> {
    /// The errors of `@c_layout`, `@c_union` and `@opaque` on what they do not mark.
    pub(super) fn type_marks_check(&mut self, marks: &MarksRead, kind: &SignatureKind) {
        if *kind == SignatureKind::Error {
            return;
        }
        let is_c_union = matches!(kind, SignatureKind::CUnion(_));
        if !matches!(kind, SignatureKind::Struct(_)) {
            self.mark_misplaced_report(marks.c_layout, "`@c_layout` marks a struct");
            self.mark_misplaced_report(marks.opaque, "`@opaque` marks a struct");
        }
        if !is_c_union {
            self.mark_misplaced_report(marks.c_union, "`@c_union` marks a union");
        }
        if let SignatureKind::Struct(fields) = kind
            && let Some(span) = marks.c_layout
        {
            self.c_members_check(span, "`@c_layout` struct", fields);
        }
        if let SignatureKind::CUnion(members) = kind
            && let Some(span) = marks.c_union
        {
            self.c_members_check(span, "`@c_union`", members);
        }
        if let Some(span) = marks.c_union.filter(|_| is_c_union && !self.is_interface()) {
            let message = "`@c_union` stands only in a `.ni`, where a binding declares what C does".to_owned();
            self.error(Code::MarkInvalid, message, span, "outside a `.ni`");
        }
    }

    fn mark_misplaced_report(&mut self, mark: Option<Span>, message: &str) {
        if let Some(span) = mark {
            self.error(Code::MarkInvalid, message.to_owned(), span, "on none");
        }
    }

    /// The fields of a struct or union of C's, `marked`, that C has no place for: none at all, and a `b1`, which is a bit
    /// of an integer. A field without a size is found with the layouts, `c_sizes_check`.
    fn c_members_check(&mut self, mark: Span, marked: &str, fields: &[FieldSignature]) {
        if fields.is_empty() {
            let message = format!("a {marked} has a field, since C has no empty one");
            self.error(Code::MarkInvalid, message, mark, "of no field");
        }
        for field in fields.iter().filter(|field| field.field_type.as_scalar() == Some(Scalar::B1)) {
            let name = name_text(self.db, field.name);
            let message = format!("`{name}` is a `b1`, a bit, and a {marked} has fields of whole bytes, a `b8`");
            self.error(Code::MarkInvalid, message, mark, "holds a bit");
        }
    }

    /// Whether the declaration stands in a `.ni`.
    pub(super) fn is_interface(&self) -> bool {
        let path = self.scope.file.path(self.db);
        path.extension().is_some_and(|extension| extension == crate::loader::INTERFACE_EXTENSION)
    }
}

/// The errors of the fields without a size in a `@c_layout` struct or a `@c_union`, R-058: C has no such type, and C++
/// gives it a byte.
pub(super) fn c_sizes_check(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    let signature = queries::declaration_signature(db, declaration);
    let (SignatureKind::Struct(fields) | SignatureKind::CUnion(fields)) = &signature.kind else { return Vec::new() };
    let is_c_union = matches!(signature.kind, SignatureKind::CUnion(_));
    if !is_c_union && !signature.is_c_layout {
        return Vec::new();
    }
    let mark = if is_c_union { "`@c_union`" } else { "`@c_layout`" };
    let marked = if is_c_union { mark } else { "`@c_layout` struct" };
    if !signature.parameters.is_empty() {
        return Vec::new();
    }
    let Some(syntax) = queries::declaration_syntax(db, declaration) else { return Vec::new() };
    let view = View::new(&syntax);
    let Some(name) = view.declaration().and_then(|declared| view.slot(declared, 0)) else { return Vec::new() };
    let is_sizeless =
        |field: &&FieldSignature| !field.field_type.is_error() && type_layout(db, field.field_type).size == 0;
    let error = |field: &FieldSignature| {
        let field_name = name_text(db, field.name);
        let message = format!("`{field_name}` has no size, and a {marked} holds none such, since C has none");
        Diagnostic::error(Code::MarkInvalid, message).with_primary(view.token_span(name), format!("marked {mark}"))
    };
    fields.iter().filter(is_sizeless).map(error).collect()
}

// ------------------------------------------------------------------------------------------------ the types that cross

/// The most bytes a struct passed by value is aligned to: past it Win64 and SysV both pass its address and differ in
/// who copies it, R-303.
const C_VALUE_ALIGN_MAX: u32 = 16;

/// Which way a value crosses between nya and C.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Crossing {
    ToC,
    FromC,
}

/// Why a value of `written` does not cross to or from C by value, `None` where C has its type, R-303.
fn c_value_refusal(db: Db<'_>, written: Type, crossing: Crossing) -> Option<Refusal> {
    if is_long_double(db, written) {
        return None;
    }
    if array_element(db, written).is_some() {
        return Some(Refusal::new(written, "is an array, which C passes by a pointer to its first element"));
    }
    if is_cyclic(db, written) {
        return None;
    }
    let refusal = c_type_refusal(db, written, crossing);
    let align = type_layout(db, written).align;
    if refusal.is_none() && align > C_VALUE_ALIGN_MAX && written.as_declared(db).is_some() {
        let reason =
            format!("is aligned to {align} bytes, and C passes a struct aligned to {C_VALUE_ALIGN_MAX} at most");
        return Some(Refusal::new(written, reason));
    }
    refusal
}

/// Whether a function of the result `written` gives no value: `void`, or none since it never returns.
fn is_no_value(db: Db<'_>, written: Type) -> bool {
    let is_void = written.as_named(db).is_some_and(|named| queries::language_item(db, "void") == Some(named));
    is_void || written.is_never(db)
}

/// Why C has no type for `written`, itself or a part it holds.
fn c_type_refusal(db: Db<'_>, written: Type, crossing: Crossing) -> Option<Refusal> {
    match *written.key(db) {
        TypeKey::Scalar(Scalar::B1) => Some(Refusal::new(written, "is a bit, and C has whole bytes, a `b8`")),
        TypeKey::Lanes(Lanes { lane, .. }) if lane.is_boolean() => {
            Some(Refusal::new(written, "is a vector of truth values, which C does not have"))
        }
        TypeKey::Lanes(lanes) if lanes.is_matrix() => Some(Refusal::new(written, "is a matrix, which C does not have")),
        TypeKey::Function { .. } | TypeKey::KnownFunction(_) => {
            Some(Refusal::new(written, "is a function of nya, and C calls a `c_fn`"))
        }
        TypeKey::Tuple(_) | TypeKey::Union(_) => Some(Refusal::new(written, "is no type of C's")),
        TypeKey::Named(_) | TypeKey::Instance { .. } => c_declared_refusal(db, written, crossing),
        TypeKey::Error
        | TypeKey::Scalar(_)
        | TypeKey::Lanes(_)
        | TypeKey::Pointer { .. }
        | TypeKey::CFunction(_)
        | TypeKey::Variant { .. }
        | TypeKey::VariantBare(_)
        | TypeKey::ListEnd
        | TypeKey::List { .. }
        | TypeKey::Parameter(_)
        | TypeKey::Value(_)
        | TypeKey::Storage { .. }
        | TypeKey::Member { .. } => None,
    }
}

/// `c_type_refusal` of a declared type: C has a `@c_layout` struct and a `@c_union` of types it has, an array in one, a
/// `distinct` of what it has, an optional pointer and an enum's integer.
fn c_declared_refusal(db: Db<'_>, written: Type, crossing: Crossing) -> Option<Refusal> {
    if written.is_optional_pointer(db) {
        return None;
    }
    if let Some(base) = written.distinct_base(db) {
        return c_type_refusal(db, base, crossing);
    }
    if let Some(element) = array_element(db, written) {
        // Each would be checked in a loop, R-329.
        if crossing == Crossing::FromC && holds_boolean(db, element) {
            harness::not_supported("P3");
        }
        return c_type_refusal(db, element, crossing);
    }
    let (declaration, _) = written.as_declared(db)?;
    let signature = queries::declaration_signature(db, declaration);
    match members_of(db, written) {
        Members::Fields(fields) if signature.is_c_layout => {
            fields.iter().find_map(|field| c_type_refusal(db, field.field_type, crossing))
        }
        // What C left in a member is checked where the member is read, `c_union_read_check`.
        Members::Overlaid(members) => {
            members.iter().find_map(|member| c_type_refusal(db, member.field_type, Crossing::ToC))
        }
        // C may give an integer that a closed enum does not name, which R-329 checks where it is first read.
        Members::Values(signature) if !signature.open && crossing == Crossing::FromC => harness::not_supported("P3"),
        Members::Values(_) | Members::Error => None,
        Members::Fields(_) => Some(Refusal::new(written, "is no `@c_layout` struct, so C does not have it")),
        Members::Variants(_) | Members::None => Some(Refusal::new(written, "is no type of C's")),
    }
}

/// Whether a value of `written` holds a `b8`, whose byte C may have left neither 0 nor 1, R-329. A C union holds none
/// until a member is read.
fn holds_boolean(db: Db<'_>, written: Type) -> bool {
    if let Some(element) = array_element(db, written) {
        return holds_boolean(db, element);
    }
    if written.as_scalar().is_some() || written.is_pointer(db) {
        return written.as_scalar() == Some(Scalar::B8);
    }
    let Members::Fields(fields) = members_of(db, written) else { return false };
    fields.iter().any(|field| holds_boolean(db, field.field_type))
}

/// The type of an array's elements, a struct whose one field is a storage, R-277; `None` for any other type.
fn array_element(db: Db<'_>, written: Type) -> Option<Type> {
    let Members::Fields(fields) = members_of(db, written) else { return None };
    let [only] = fields.as_slice() else { return None };
    let TypeKey::Storage { element, .. } = *only.field_type.key(db) else { return None };
    Some(element)
}

impl SignatureReader<'_> {
    /// The errors of the parameters and the result of a `@c_import` whose types C does not have. `types` are the
    /// parameters' as the function's syntax lists them.
    pub(super) fn c_import_types_check(&mut self, function: NodeIndex, parameters: &[Type], result: Type) {
        let listed = self.view.slot(function, 1).map(|list| self.view.children(list)).unwrap_or_default();
        for (parameter, &written) in listed.into_iter().zip(parameters) {
            let parameter = self.view.unmarked(parameter).unwrap_or(parameter);
            self.c_import_type_check(parameter, written, Crossing::ToC);
        }
        if is_no_value(self.db, result) {
            return;
        }
        if let Some(node) = self.view.slot(function, 2) {
            self.c_import_type_check(node, result, Crossing::FromC);
        }
    }

    fn c_import_type_check(&mut self, node: NodeIndex, written: Type, crossing: Crossing) {
        if let Some(refusal) = c_value_refusal(self.db, written, crossing) {
            let message = refusal.message(self.db, written, "does not cross to C by value");
            self.error(Code::MarkInvalid, message, self.view.span(node), "crosses to C");
        }
    }
}

/// The error of an operator over `operands`, with what a program does instead where one is a `c_longdouble`.
pub(super) fn long_double_help(db: Db<'_>, error: Diagnostic, operands: &[Type]) -> Diagnostic {
    if !operands.iter().any(|&operand| is_long_double(db, operand)) {
        return error;
    }
    error.with_help("nya has no number of `long double`'s format: a C function has to convert it, to a `c_double`")
}

/// Whether `written` is C's `long double`, `c_longdouble`, R-304.
pub(super) fn is_long_double(db: Db<'_>, written: Type) -> bool {
    let holds_storage = |named: &Declaration| {
        let SignatureKind::Struct(fields) = &queries::declaration_signature(db, *named).kind else { return false };
        matches!(fields.as_slice(), [only] if matches!(only.field_type.key(db), TypeKey::Storage { .. }))
    };
    // Few structs are of its form, and only those ask for the item.
    let named = written.as_named(db).filter(holds_storage);
    named.is_some_and(|named| queries::language_item(db, "c_longdouble") == Some(named))
}

impl SignatureReader<'_> {
    /// `meta.c_type("unsigned long")`, what C's number type of that name is on the target, R-304.
    pub(super) fn c_number_read(&mut self, name: NodeIndex) -> Type {
        let is_text = self.view.kind(name) == NodeKind::String;
        let written = is_text.then(|| string_value(&self.view, name)).flatten().unwrap_or_default();
        match lang::c_number(queries::target(self.db), &written) {
            Some(CNumber::Scalar(scalar)) => Type::scalar(scalar),
            Some(CNumber::LongDouble(LongDouble { unit, count })) => {
                Type::storage(self.db, Type::scalar(unit), Type::value(self.db, count))
            }
            None => {
                let message = format!("`{}` names no number type of C's", self.view.text(name));
                self.error(
                    Code::KindWrong,
                    message,
                    self.view.span(name),
                    "a name such as \"unsigned long\" goes here",
                );
                Type::ERROR
            }
        }
    }

    /// `c_fn(fn(...) -> R)`, the address of a C function, R-201, over the function type at `node`.
    pub(super) fn c_function_type_read(&mut self, node: NodeIndex) -> Type {
        let function = self.type_read(node);
        if function.is_error() {
            return Type::ERROR;
        }
        if function.as_function(self.db).is_none() {
            let message = format!(
                "`c_fn` takes a function type, `c_fn(fn(...) -> ...)`, and `{}` is none",
                type_name(self.db, function)
            );
            self.error(Code::KindWrong, message, self.view.span(node), "no function type");
            return Type::ERROR;
        }
        Type::c_function(self.db, function)
    }
}

// ------------------------------------------------------------------------------------------------- C's values in a body

/// Whether C may leave a result of the type `result` no value of it, so that the call's result is read by
/// `Expression::FromC`, R-329.
pub(super) fn c_result_needs_check(db: Db<'_>, result: Type) -> bool {
    !is_cyclic(db, result) && holds_boolean(db, result)
}

impl BodyChecker<'_> {
    /// The result of the C call `called`, checked where it or a part of it may be no value of its type, R-329.
    pub(super) fn c_result_push(&mut self, called: u32, site: u32) -> u32 {
        let result = self.type_of(called);
        if !c_result_needs_check(self.db, result) {
            return called;
        }
        self.push_at(Expression::FromC(called), result, site)
    }

    /// `meta.c_union_read(T, value)`, the call at `call`, R-227: the bytes of a C union read as those of one of its
    /// members, which C may have left no value of the member's type, R-329.
    pub(super) fn c_union_read_check(&mut self, call: NodeIndex, type_node: NodeIndex, node: NodeIndex) -> u32 {
        let wanted = self.type_read(type_node);
        let place = self.place_check(node, false);
        let written = self.body.place_types[place as usize];
        if wanted.is_error() || written.is_error() || written.is_never(self.db) {
            return self.error_expression();
        }
        let Members::Overlaid(members) = members_of(self.db, written) else {
            let message = format!("`meta.c_union_read` reads a `@c_union`, and `{}` is none", self.name(written));
            self.error(Code::TypeMismatch, message, self.view.span(node), "no C union");
            return self.error_expression();
        };
        if !members.iter().any(|member| member.field_type == wanted) {
            let message = format!("`{}` has no member of type `{}`", self.name(written), self.name(wanted));
            self.error(Code::TypeMismatch, message, self.view.span(type_node), "no member's type");
            return self.error_expression();
        }
        // A member that holds itself has its error at its declaration.
        if is_cyclic(self.db, wanted) {
            return self.error_expression();
        }
        if let Some(refusal) = c_type_refusal(self.db, wanted, Crossing::FromC) {
            let message = refusal.message(self.db, wanted, "is not read from a C union");
            self.error(Code::TypeMismatch, message, self.view.span(type_node), "read from C");
            return self.error_expression();
        }
        let pointer = self.address_push(place, false);
        // The same address as a pointer to the member, since every member lies at the union's start.
        let index = self.literal_push(0, Type::scalar(Scalar::U64));
        let member = self.push(Expression::Element { pointer, index }, wanted.pointer_to(self.db, false));
        let place = self.place_push(Place::Pointee(member), wanted);
        let read = self.place_value(place);
        if !holds_boolean(self.db, wanted) {
            return read;
        }
        self.push_at(Expression::FromC(read), wanted, self.view.start(call))
    }

    /// Reports the call through a `c_fn` whose parameters or result C does not have, R-201. It is found at the call and
    /// not where the `c_fn` is written, since a struct may hold a callback over itself, whose layout is not known there.
    pub(super) fn c_function_refused(&mut self, parameters: &[Type], result: Type, callee: NodeIndex) -> bool {
        let given = (!is_no_value(self.db, result)).then_some((result, Crossing::FromC));
        let taken = parameters.iter().map(|&parameter| (parameter, Crossing::ToC));
        for (written, crossing) in taken.chain(given) {
            let Some(refusal) = c_value_refusal(self.db, written, crossing) else { continue };
            let message = refusal.message(self.db, written, "does not cross to C by value");
            self.error(Code::MarkInvalid, message, self.view.span(callee), "a C function of it");
            return true;
        }
        false
    }

    /// An argument behind the parameters of a variadic C function, R-057: a value of a type C has, promoted as C does.
    pub(super) fn variadic_argument_check(&mut self, argument: NodeIndex) -> u32 {
        let value = self.expression_check(argument, None);
        let written = self.type_of(value);
        if written.is_error() || written.is_never(self.db) {
            return value;
        }
        if let Some(refusal) = c_value_refusal(self.db, written, Crossing::ToC) {
            let message = refusal.message(self.db, written, "does not cross to C by value");
            self.error(Code::TypeMismatch, message, self.view.span(argument), "passed to C");
            return self.error_expression();
        }
        let Some(number) = c_number(self.db, written) else { return value };
        let is_enum = written.as_number(self.db).is_none();
        let passed = if is_enum { self.push(Expression::Recast(value), Type::scalar(number)) } else { value };
        promote_as_c(&mut self.body, passed, number);
        passed
    }
}

/// The number C sees in a value of `written`: a number's own, and an enum's integer.
pub(super) fn c_number(db: Db<'_>, written: Type) -> Option<Scalar> {
    if let Some(number) = written.as_number(db) {
        return Some(number);
    }
    let signature = queries::declaration_signature(db, written.as_named(db)?);
    let SignatureKind::Enum(enumeration) = &signature.kind else { return None };
    Some(enumeration.backing)
}

/// Converts a number as C does behind the parameters of a variadic function: a `f32` to a `f64`, and an integer
/// narrower than `c_int` to one. Every other value passes as it is.
fn promote_as_c(body: &mut CheckedBody, value: u32, number: Scalar) {
    let promoted = match number {
        Scalar::F32 => Scalar::F64,
        scalar if !scalar.is_float() && scalar.bits() < Scalar::S32.bits() => Scalar::S32,
        _ => return,
    };
    body.converted[value as usize] = Type::scalar(promoted);
}
