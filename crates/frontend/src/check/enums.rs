//! Enums, R-037.
//!
//! A declaration becomes an `EnumSignature` in `enum_signature_read`:
//! 1. `backing_type_read` reads the integer type it states, or `backing_type_required` reports that it must state one.
//! 2. `numbered_values_read` gives each name its integer, stated or counted on, and reports one that does not fit or
//!    that another name has.
//! 3. `smallest_backing_type` chooses the type of an enum that states none.
//!
//! A body then uses the signature, each function a use of its own: a value by its name (`enum_member_value`,
//! `enum_literal_check`), its integer (`enum_integer_check`), all values (`enum_values_check`), the value of an integer
//! (`enum_from_integer_check`) and the comparison of two values (`enum_comparison_check`). What a `switch` over one
//! matches is `patterns.rs`'s. `enum_name_taken` says which names a constant or function attached to an enum may not
//! have.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use harness::intern::NameId;

use super::clauses::is_declared_as;
use super::folding::NotFolded;
use super::generics::{Members, instance_function, members_of, type_operator};
use super::integers::{literal_parse, number_literal};
use super::names::{Found, path_names, path_texts, path_walk, type_constant_seen};
use super::patterns::variant_find;
use super::signatures::{SignatureReader, states_no_number};
use super::types::type_name;
use super::{Arm, Block, BodyChecker, Db, Expression, Pattern, Place, SignatureKind, Statement, Type, View};
use crate::database::{self as queries, Declaration, Instance, declaration_name, name_intern, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::exact::{FoldValue, Number};
use crate::interpret::Value;
use crate::lang::{self, Integer, Intrinsic, Operation, Scalar};
use crate::syntax::{NodeIndex, NodeKind};

/// The function every enum has by itself, R-037.
pub(super) const FROM_VALUE: &str = "from_value";
/// The function whose attachment orders a type, R-037, R-223.
const COMPARE: &str = "compare";

/// The backing types an enum that states none chooses from, smallest first.
const SMALLEST_BACKING_TYPES: [Scalar; 5] = [Scalar::U8, Scalar::U16, Scalar::U32, Scalar::U64, Scalar::U128];

/// A value an enum names: its bits in the backing type, the others zero.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EnumValue {
    pub name: NameId,
    pub bits: u128,
}

/// An enum's integer type and its named values in declaration order, no two of one integer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EnumSignature {
    pub backing: Scalar,
    /// Whether it also holds the integers it does not name.
    pub open: bool,
    pub values: Arc<[EnumValue]>,
}

/// What `stated_integer_read` calls the integer of an enum's value.
const ENUM_VALUE: &str = "an enum's value";

/// The marks that fix an enum's integers for what lies outside the program, R-233, R-227.
#[derive(Clone, Copy, Default)]
pub(super) struct EnumMarks {
    pub serialized: bool,
    pub c_layout: bool,
}

/// A name with its integer, before the backing type is known.
#[derive(Clone, Copy)]
struct NumberedValue {
    name: NameId,
    integer: Integer,
    /// The stated integer, or the name of a value that states none.
    integer_span: Span,
}
const _: () = assert!(size_of::<NumberedValue>() == 48);

/// What a value that states no integer has.
#[derive(Clone, Copy)]
enum Counted {
    Integer(Integer),
    /// The value before has the largest integer of 128 bits.
    TooLarge,
    /// The value before is in error.
    Unknown,
}

/// A type that is an enum, with its declaration's signature.
pub(super) struct EnumType {
    pub written: Type,
    pub signature: EnumSignature,
}

/// How an ordering operator reads the answer of `compare`: `<` holds where it is `less`, `<=` where it is not
/// `greater`.
struct OrderingOperator {
    answer_name: &'static str,
    comparison: Operation,
}

/// The enum a declaration declares, `None` for any other and for one in error.
pub(super) fn declared_enum_signature(db: Db<'_>, declaration: Declaration) -> Option<EnumSignature> {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Enum(signature) => Some(signature.clone()),
        _ => None,
    }
}

/// Whether a declaration is an enum with a value of that name. No other declaration's signature is asked for.
pub(crate) fn has_enum_value(db: Db<'_>, declaration: Declaration, name: &str) -> bool {
    is_declared_as(db, declaration, NodeKind::Enum) && variant_find(db, declaration, name).is_some()
}

/// The value an enum gives a name, found by a binary search.
pub(super) fn enum_value_named(db: Db<'_>, enumeration: &EnumType, name: &str) -> Option<EnumValue> {
    let index = variant_find(db, enumeration.written.as_named(db)?, name)?;
    Some(enumeration.signature.values[index])
}

/// `enum_value_names`' body.
pub(crate) fn enum_value_names_build(db: Db<'_>, declaration: Declaration) -> Arc<[NameId]> {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return Arc::default() };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    let enumeration = value.filter(|&value| view.kind(value) == NodeKind::Enum);
    let members = enumeration.and_then(|value| view.slot(value, 2)).map(|list| view.children(list));
    let names = members.unwrap_or_default().into_iter().filter_map(|member| view.slot(view.unmarked(member)?, 0));
    let mut names: Vec<NameId> = names.map(|name| name_intern(db, view.token_text(name))).collect();
    names.sort_unstable_by_key(|&name| name_text(db, name));
    names.into()
}

impl SignatureReader<'_> {
    /// `enum u8 { ... }`, `enum open u8 { ... }` or `enum { ... }`; an enum with an error of its own is none, so that
    /// no use of it is a second error.
    pub(super) fn enum_signature_read(&mut self, node: NodeIndex, marks: EnumMarks) -> SignatureKind {
        let errors_before = self.diagnostics.len();
        // A `requires` or a `limit` behind the members is P5's.
        if self.view.slot(node, 3).is_some() || self.view.slot(node, 4).is_some() {
            harness::not_supported("P5");
        }
        let open = self.view.is_open_enum(node);
        let stated = match self.view.slot(node, 1) {
            Some(head) => self.backing_type_read(head),
            // The parser reports an `enum open` without its type.
            None if open => return SignatureKind::Error,
            None => {
                self.backing_type_required(node, marks);
                None
            }
        };
        let values = self.numbered_values_read(node, stated, marks);
        if self.diagnostics.len() > errors_before {
            return SignatureKind::Error;
        }
        let backing = stated.unwrap_or_else(|| smallest_backing_type(&values));
        let values = values.iter().map(|value| EnumValue {
            name: value.name,
            bits: lang::integer_literal(backing, value.integer).expect("the value was read in the backing type"),
        });
        SignatureKind::Enum(EnumSignature { backing, open, values: values.collect() })
    }

    fn backing_type_read(&mut self, head: NodeIndex) -> Option<Scalar> {
        let written = self.type_read(head);
        if written.is_error() {
            return None;
        }
        let backing = written.as_scalar().filter(|scalar| scalar.is_integer());
        if backing.is_none() {
            let message = format!("an enum is backed by an integer type, not by `{}`", type_name(self.db, written));
            self.error(Code::TypeMismatch, message, self.view.token_span(head), "no integer type");
        }
        backing
    }

    /// The error of an enum that states no type though its integers mean something outside the program.
    fn backing_type_required(&mut self, node: NodeIndex, marks: EnumMarks) {
        let what = if marks.serialized {
            "a `@serialized` enum is read back by later versions"
        } else if marks.c_layout {
            "a `@c_layout` enum is read by C"
        } else {
            return;
        };
        let message = format!("{what}, so it states its integer type");
        let error = Diagnostic::error(Code::TypeUnstated, message)
            .with_primary(self.view.token_span(node), "of which type?")
            .with_help("state it, `enum u32 { ... }`");
        self.diagnostics.push(error);
    }

    /// The named values in declaration order, each error of one reported and the value left out.
    fn numbered_values_read(
        &mut self,
        node: NodeIndex,
        stated: Option<Scalar>,
        marks: EnumMarks,
    ) -> Vec<NumberedValue> {
        let members = self.view.slot(node, 2).map(|list| self.view.children(list)).unwrap_or_default();
        let mut names = BTreeSet::new();
        // Each integer's bits and the index of the value that has it.
        let mut named_integers: BTreeMap<u128, usize> = BTreeMap::new();
        let mut values: Vec<NumberedValue> = Vec::new();
        let mut counted = Counted::Integer(Integer::positive(0));
        for member in members {
            let name = self.member_name_read(member, &mut names);
            if name_text(self.db, name) == FROM_VALUE {
                let message = from_value_taken_message();
                self.error(Code::NameTaken, message, self.view.token_span(member), "a value under that name");
            }
            let stated_value = self.view.slot(member, 2);
            if stated_value.is_none() && marks.serialized {
                self.serialized_value_missing(member, name);
                continue;
            }
            let integer = match stated_value {
                Some(value) => self.stated_integer_read(value, stated, ENUM_VALUE),
                None => self.counted_integer_take(counted, member),
            };
            let integer_span = stated_value.map_or(self.view.token_span(member), |value| self.view.span(value));
            counted = Counted::Unknown;
            let Some(integer) = integer else { continue };
            let value = NumberedValue { name, integer, integer_span };
            let Some(bits) = self.bits_in_backing_type(value, stated) else { continue };
            counted = integer_plus_one(integer).map_or(Counted::TooLarge, Counted::Integer);
            match named_integers.get(&bits) {
                Some(&first) => self.integer_named_twice(value, values[first]),
                None => {
                    named_integers.insert(bits, values.len());
                    values.push(value);
                }
            }
        }
        values
    }

    fn serialized_value_missing(&mut self, member: NodeIndex, name: NameId) {
        let name = name_text(self.db, name);
        let message = format!("`{name}` states no value, which a `@serialized` enum's values all do");
        self.error(Code::BodyMissing, message, self.view.token_span(member), "of which value?");
    }

    /// The integer counted for a value that states none; `None` once reported that the count passed 128 bits.
    fn counted_integer_take(&mut self, counted: Counted, member: NodeIndex) -> Option<Integer> {
        match counted {
            Counted::Integer(integer) => Some(integer),
            Counted::TooLarge => {
                let name = self.view.token_text(member);
                let message = format!("`{name}` counts on past {}, the largest integer", u128::MAX);
                self.error(Code::LiteralInvalid, message, self.view.token_span(member), "out of range");
                None
            }
            Counted::Unknown => None,
        }
    }

    /// The integer that `what` states, an enum's value after its `=` or a niche: a literal, an integer constant by its
    /// name, or operators over those.
    pub(super) fn stated_integer_read(
        &mut self,
        value: NodeIndex,
        stated: Option<Scalar>,
        what: &str,
    ) -> Option<Integer> {
        if let Some((negative, number)) = number_literal(&self.view, value) {
            return match literal_parse(&self.view.number_text(number, negative)) {
                Ok(number) => self.integer_of_number(&number, value, what),
                Err(error) => {
                    self.diagnostics.extend(error.diagnostic(self.view.span(value)));
                    None
                }
            };
        }
        match self.stated_value_fold(value, stated) {
            Ok(FoldValue::Number(number)) => return self.integer_of_number(&number, value, what),
            // An untyped scalar value, R-100.
            Ok(FoldValue::Character(character)) => return Some(Integer::positive(u128::from(u32::from(character)))),
            Ok(FoldValue::Boolean(_)) => self.non_integer_refuse(value, what),
            Err(NotFolded::Error(error)) => self.fold_error_report(error),
            // Its own declaration says why.
            Err(NotFolded::ConstantInError) => {}
            Err(NotFolded::ConstantMissing(path)) => self.constant_missing_report(path),
            Err(NotFolded::ConstantTagged(path)) => self.tagged_read_report(self.view.span(path)),
            Err(NotFolded::HasType) if matches!(self.view.kind(value), NodeKind::Boolean | NodeKind::String) => {
                self.non_integer_refuse(value, what);
            }
            Err(NotFolded::HasType) if self.names_no_integer(value) => self.non_integer_refuse(value, what),
            // Any other expression waits for the interpreter's evaluation inside a type.
            Err(NotFolded::HasType) => harness::not_supported("P3"),
        }
        None
    }

    /// The value of a constant's name, whatever integer type it states, as the count of an array takes one, or of
    /// operators over untyped constants and those of the backing type.
    fn stated_value_fold(&self, value: NodeIndex, stated: Option<Scalar>) -> Result<FoldValue, NotFolded> {
        if matches!(self.view.kind(value), NodeKind::Identifier | NodeKind::Member) {
            let own = self.constant_scalar(value);
            return Ok(self.constant_find(value, own)?.value);
        }
        match self.untyped_value_read(value, None) {
            Err(NotFolded::HasType) if stated.is_some() => self.untyped_value_read(value, stated),
            folded => folded,
        }
    }

    fn integer_of_number(&mut self, number: &Number, value: NodeIndex, what: &str) -> Option<Integer> {
        let integer = number.integer_untyped();
        if integer.is_none() {
            let message = format!("{what} is an integer of at most 128 bits, not `{}`", number.text());
            self.error(Code::TypeMismatch, message, self.view.span(value), "no such integer");
        }
        integer
    }

    /// Whether a path names a constant whose type is no integer.
    fn names_no_integer(&self, path: NodeIndex) -> bool {
        let Some(names) = path_names(&self.view, path) else { return false };
        let Some(named) = path_walk(self.db, self.scope, &path_texts(&names)).found.declaration() else {
            return false;
        };
        if states_no_number(self.db, named) {
            return false;
        }
        let signature = queries::declaration_signature(self.db, named);
        if let SignatureKind::Constant(own) = signature.kind {
            return !own.as_number(self.db).is_some_and(Scalar::is_integer);
        }
        matches!(signature.kind, SignatureKind::Boolean(_) | SignatureKind::Float { .. } | SignatureKind::Text { .. })
    }

    fn non_integer_refuse(&mut self, value: NodeIndex, what: &str) {
        let message = format!("{what} is an integer");
        self.error(Code::TypeMismatch, message, self.view.span(value), "no integer");
    }

    /// A value's bits in the backing type, an unstated one being unsigned; `None` once reported that it does not fit.
    fn bits_in_backing_type(&mut self, value: NumberedValue, stated: Option<Scalar>) -> Option<u128> {
        let backing = stated.unwrap_or(Scalar::U128);
        if let Ok(bits) = lang::integer_literal(backing, value.integer) {
            return Some(bits);
        }
        let name = name_text(self.db, value.name);
        let integer = value.integer;
        let message = match stated {
            None => format!("`{name}` is {integer}, and only an enum of a stated signed type has negative values"),
            Some(backing) => {
                let (minimum, maximum) = backing.range();
                format!("`{name}` is {integer}, out of the range of `{backing}`, {minimum} to {maximum}")
            }
        };
        self.error(Code::LiteralInvalid, message, value.integer_span, "out of range");
        None
    }

    /// The error of a value whose integer the value `first` has: a value has one name, R-304.
    fn integer_named_twice(&mut self, value: NumberedValue, first: NumberedValue) {
        let name = name_text(self.db, value.name);
        let first_name = name_text(self.db, first.name);
        let message = format!("`{name}` and `{first_name}` are both {}, and one value has one name", value.integer);
        let error = Diagnostic::error(Code::NameTaken, message)
            .with_primary(value.integer_span, "the same integer")
            .with_secondary(first.integer_span, format!("`{first_name}` has it"))
            .with_help(format!("attach the second name as a constant, `const E.{name}: E = .{first_name};`"));
        self.diagnostics.push(error);
    }
}

/// The integer after `integer`, `None` past 128 bits.
fn integer_plus_one(integer: Integer) -> Option<Integer> {
    if integer.negative {
        return Some(Integer::negative(integer.magnitude - 1));
    }
    integer.magnitude.checked_add(1).map(Integer::positive)
}

fn smallest_backing_type(values: &[NumberedValue]) -> Scalar {
    let holds_all =
        |backing: &Scalar| values.iter().all(|value| lang::integer_literal(*backing, value.integer).is_ok());
    SMALLEST_BACKING_TYPES.into_iter().find(holds_all).expect("each value was read in the widest of them")
}

fn ordering_operator(symbol: &str) -> Option<OrderingOperator> {
    let operator = |answer_name, comparison| Some(OrderingOperator { answer_name, comparison });
    match symbol {
        "<" => operator("less", Operation::Equal),
        "<=" => operator("greater", Operation::NotEqual),
        ">" => operator("greater", Operation::Equal),
        ">=" => operator("less", Operation::NotEqual),
        _ => None,
    }
}

fn from_value_taken_message() -> String {
    format!("every enum has a `{FROM_VALUE}` of its own")
}

/// What an attached constant or function may not be named: like a value of its enum, or like the `from_value` every
/// enum has. `None` for a free name and for the member of any other type.
pub(super) fn enum_name_taken(db: Db<'_>, owner: Declaration, name: &str) -> Option<String> {
    declared_enum_signature(db, owner)?;
    if name == FROM_VALUE {
        return Some(from_value_taken_message());
    }
    variant_find(db, owner, name).map(|_| format!("`{}` names a value `{name}`", declaration_name(db, owner)))
}

/// The bits of a constant of an enum's, an integer or a boolean type; `None` for one without a value, which its own
/// declaration reports.
pub(super) fn constant_bits(db: Db<'_>, constant: Declaration) -> Option<u128> {
    let evaluation = queries::constant_count_value(db, Instance::of(db, constant));
    evaluation.outcome.as_ref().ok().map(Value::scalar_bits)
}

impl BodyChecker<'_> {
    /// The enum a value's type is, itself or read through one pointer, R-283.
    pub(super) fn enum_of_value(&self, written: Type) -> Option<EnumType> {
        let written = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        match members_of(self.db, written) {
            Members::Values(signature) => Some(EnumType { written, signature }),
            _ => None,
        }
    }

    /// The enum a node names as a type, `Direction` or `compass.Direction`, a compile time parameter's argument among
    /// them.
    pub(super) fn enum_of_type_node(&self, node: NodeIndex) -> Option<EnumType> {
        if let Some(argument) = self.type_argument_find(node) {
            return self.enum_of_value(argument).filter(|enumeration| enumeration.written == argument);
        }
        let (names, walk) = self.path_follow(node)?;
        if walk.steps.len() < names.len() {
            return None;
        }
        let declaration = walk.found.declaration()?;
        let signature = declared_enum_signature(self.db, declaration)?;
        Some(EnumType { written: Type::named(self.db, declaration), signature })
    }

    /// Whether a type is an error, or its declaration has one, which that declaration reports.
    pub(super) fn is_type_in_error(&self, written: Type) -> bool {
        written.is_error() || matches!(members_of(self.db, written), Members::Error)
    }

    // ------------------------------------------------------------------------------------------ a value by its name

    /// `Direction.north`, `None` for a member that names no value of an enum.
    pub(super) fn enum_member_value(&mut self, member: NodeIndex) -> Option<u32> {
        let object = self.view.slot(member, 0)?;
        let enumeration = self.enum_of_type_node(object)?;
        let (name, _) = self.member_name(member);
        let value = enum_value_named(self.db, &enumeration, name)?;
        Some(self.enum_value_push(value, enumeration.written))
    }

    /// `.north` where an enum is wanted: a value it names, or a constant attached to it, a value's second name, R-304.
    pub(super) fn enum_literal_check(&mut self, node: NodeIndex, enumeration: &EnumType) -> u32 {
        let (name, span) = self.member_name(node);
        if let Some(value) = enum_value_named(self.db, enumeration, name) {
            return self.enum_value_push(value, enumeration.written);
        }
        if let Some(constant) = self.attached_constant_find(enumeration.written, name) {
            return self.declaration_value(constant, name, node, None);
        }
        let message = format!("`{}` has no value `{name}`", self.name(enumeration.written));
        self.error(Code::FieldUnknown, message, span, "no such value");
        self.error_expression()
    }

    pub(super) fn attached_constant_find(&self, enumeration: Type, name: &str) -> Option<Found> {
        let found = type_constant_seen(self.db, self.scope.file, enumeration, name);
        matches!(found, Found::Declarations(_)).then_some(found)
    }

    /// A value of an enum written with a payload, `.north(1)` or `Direction.north()`.
    pub(super) fn enum_payload_refuse(&mut self, enumeration: Type, name: &str, span: Span) {
        let message = format!("a value of the enum `{}` takes no payload, `.{name}`", self.name(enumeration));
        self.error(Code::ArgumentsInvalid, message, span, "this value");
    }

    fn enum_value_push(&mut self, value: EnumValue, enumeration: Type) -> u32 {
        self.literal_push(value.bits, enumeration)
    }

    // ------------------------------------------------------------------------------------ values and their integers

    /// `meta.enum_value(e)`, the integer of an enum value.
    pub(super) fn enum_integer_check(&mut self, argument: NodeIndex) -> u32 {
        let value = self.expression_check(argument, None);
        let written = self.type_of(value);
        if self.is_type_in_error(written) {
            return self.error_expression();
        }
        let Some(enumeration) = self.enum_of_value(written) else {
            let message = format!("expected an enum value, found `{}`", self.name(written));
            self.error(Code::TypeMismatch, message, self.view.span(argument), "no enum");
            return self.error_expression();
        };
        self.body.converted[value as usize] = enumeration.written;
        self.push(Expression::Recast(value), Type::scalar(enumeration.signature.backing))
    }

    /// `meta.values(E)`, the values an enum names in declaration order, as a slice over read-only memory.
    pub(super) fn enum_values_check(&mut self, argument: NodeIndex) -> u32 {
        let enumeration = self.type_read(argument);
        if self.is_type_in_error(enumeration) {
            return self.error_expression();
        }
        let Members::Values(signature) = members_of(self.db, enumeration) else {
            let message = format!("`{}` is no enum, whose values `meta.values` lists", self.name(enumeration));
            self.error(Code::TypeMismatch, message, self.view.span(argument), "no enum");
            return self.error_expression();
        };
        let Some(slice) = queries::language_item(self.db, "slice") else {
            let message = "`meta.values` gives a `Slice`, and `language/core.nl` marks no `@lang(.slice)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, self.view.span(argument), "a slice");
            return self.error_expression();
        };
        let start = self.body.integers.len() as u32;
        self.body.integers.extend(signature.values.iter().map(|value| value.bits));
        let values = [start, self.body.integers.len() as u32];
        let slice_type = Type::declared(self.db, slice, &[enumeration.pointer_to(self.db, false)]);
        self.push(Expression::EnumValues { backing: signature.backing, values }, slice_type)
    }

    /// The enum whose own `from_value` a member names.
    pub(super) fn enum_of_from_value(&self, callee: NodeIndex) -> Option<EnumType> {
        if self.view.kind(callee) != NodeKind::Member || self.member_name(callee).0 != FROM_VALUE {
            return None;
        }
        self.enum_of_type_node(self.view.slot(callee, 0)?)
    }

    /// `E.from_value(n)`, an `?E`: the value whose integer is `n`, or `.none` where a closed enum names none.
    pub(super) fn enum_from_integer_check(
        &mut self,
        callee: NodeIndex,
        enumeration: &EnumType,
        arguments: &[NodeIndex],
    ) -> u32 {
        let backing = enumeration.signature.backing;
        let &[argument] = arguments else {
            let message = format!("`{FROM_VALUE}` takes one `{backing}`, given {}", arguments.len());
            self.error(Code::ArgumentsInvalid, message, self.member_name(callee).1, "called here");
            return self.arguments_alone(arguments, false);
        };
        let integer = self.expression_check(argument, Some(Type::scalar(backing)));
        if self.type_of(integer).is_error() {
            return self.error_expression();
        }
        let Some(Ok(option)) = type_operator(self.db, "?_", &[enumeration.written]) else {
            // The prelude's own errors say why it declares no option.
            return self.error_expression();
        };
        if enumeration.signature.open {
            return self.some_enum_value_push(integer, enumeration.written, option);
        }
        self.rows_unwritten(|checker| checker.closed_enum_from_integer_push(integer, enumeration, option))
    }

    /// `{ let number := integer; switch number { case <every integer named>: { .some(...) }; case _: { .none }; } }`.
    fn closed_enum_from_integer_push(&mut self, integer: u32, enumeration: &EnumType, option: Type) -> u32 {
        let backing = Type::scalar(enumeration.signature.backing);
        let number = self.local_push(backing, false);
        let mut arms = Vec::with_capacity(2);
        if !enumeration.signature.values.is_empty() {
            let number_read = self.local_read_push(number);
            let some = self.some_enum_value_push(number_read, enumeration.written, option);
            let named = self.integer_patterns_push(&enumeration.signature.values, backing);
            arms.push(self.arm_of_patterns(named, some));
        }
        let none_index = self.option_variant(option, false);
        let none = self.push(Expression::Variant { index: none_index, payload: None }, option);
        let other = self.pattern_push(Pattern::Any, backing);
        arms.push(self.arm_of_patterns([other, other + 1], none));
        let arms = self.arms_push(arms);
        let scrutinee = self.local_read_push(number);
        let switch = self.push(Expression::Switch { scrutinee, arms }, option);

        let statement = self.body.statements.len() as u32;
        self.body.statements.push(Statement::Let { local: number, value: integer });
        let block = self.block_push(Block { statements: [statement, statement + 1], value: Some(switch) });
        self.push(Expression::Block { block, target: None }, option)
    }

    fn some_enum_value_push(&mut self, integer: u32, enumeration: Type, option: Type) -> u32 {
        let value = self.push(Expression::Recast(integer), enumeration);
        let index = self.option_variant(option, true);
        self.push(Expression::Variant { index, payload: Some(value) }, option)
    }

    pub(super) fn local_read_push(&mut self, local: u32) -> u32 {
        let written = self.body.locals[local as usize].local_type;
        let place = self.place_push(Place::Local(local), written);
        self.push(Expression::Read(place), written)
    }

    /// A pattern for the integer of each value; their range in `CheckedBody::patterns`.
    fn integer_patterns_push(&mut self, values: &[EnumValue], backing: Type) -> [u32; 2] {
        let start = self.body.patterns.len() as u32;
        for value in values {
            self.body.integers.push(value.bits);
            let bits = self.body.integers.len() as u32 - 1;
            self.pattern_push(Pattern::Integer(bits), backing);
        }
        [start, self.body.patterns.len() as u32]
    }

    /// `case <patterns>: { value };`.
    pub(super) fn arm_of_patterns(&mut self, patterns: [u32; 2], value: u32) -> Arm {
        let statements_end = self.body.statements.len() as u32;
        let block = self.block_push(Block { statements: [statements_end, statements_end], value: Some(value) });
        Arm { patterns, guards: [0, 0], block }
    }

    fn block_push(&mut self, block: Block) -> u32 {
        self.body.blocks.push(block);
        self.body.blocks.len() as u32 - 1
    }

    // --------------------------------------------------------------------------------------------------- comparison

    /// `==`, `!=` or an ordering operator over two values of one enum, `None` for other operands or operators and for
    /// an order the enum does not have.
    pub(super) fn enum_comparison_check(&mut self, symbol: &str, operands: [u32; 2], site: u32) -> Option<u32> {
        let [left, right] = operands;
        let enumeration = self.enum_of_value(self.type_of(left))?;
        let right_enumeration = self.enum_of_value(self.type_of(right))?;
        if enumeration.written != right_enumeration.written {
            return None;
        }
        let equality = match symbol {
            "==" => Operation::Equal,
            "!=" => Operation::NotEqual,
            _ => return self.enum_ordering_check(symbol, operands, enumeration.written, site),
        };
        self.body.converted[left as usize] = enumeration.written;
        self.body.converted[right as usize] = enumeration.written;
        Some(self.integer_comparison_push(equality, enumeration.signature.backing, operands))
    }

    /// `left < right` as `compare(&left, &right) == .less`, by the one `compare` the enum's scope attaches.
    fn enum_ordering_check(&mut self, symbol: &str, operands: [u32; 2], enumeration: Type, site: u32) -> Option<u32> {
        let operator = ordering_operator(symbol)?;
        let declaration = enumeration.as_named(self.db)?;
        let compare = Instance::of(self.db, self.attached_function(declaration, COMPARE)?);
        let function = instance_function(self.db, compare)?;
        let pointer = enumeration.pointer_to(self.db, false);
        // Its declaration says what is wrong with it.
        if function.parameters.iter().chain([&function.result]).any(|&written| self.is_type_in_error(written)) {
            return Some(self.error_expression());
        }
        if function.parameters != [pointer, pointer] {
            return None;
        }
        let Members::Values(signature) = members_of(self.db, function.result) else { return None };
        let order = EnumType { written: function.result, signature };
        let answer_wanted = enum_value_named(self.db, &order, operator.answer_name)?;

        let pointers = operands.map(|operand| self.reading_pointer_push(operand));
        let answer = self.call_push(compare, &function, &pointers, site);
        let answer_wanted = self.enum_value_push(answer_wanted, function.result);
        Some(self.integer_comparison_push(operator.comparison, order.signature.backing, [answer, answer_wanted]))
    }

    /// The truth of a comparison between the integers of two enum values.
    fn integer_comparison_push(&mut self, operation: Operation, backing: Scalar, operands: [u32; 2]) -> u32 {
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(operands);
        let intrinsic = Intrinsic { operand: backing, operation, target: Scalar::B8 };
        let arguments = [start, start + 2];
        self.push(Expression::Intrinsic { intrinsic, arguments }, Type::scalar(Scalar::B8))
    }

    /// The operand where it is a pointer already, else its address.
    fn reading_pointer_push(&mut self, operand: u32) -> u32 {
        let Some((pointee, writes)) = self.type_of(operand).pointee(self.db) else {
            let place = self.place_of(operand);
            return self.address_push(place, false);
        };
        if writes {
            self.body.converted[operand as usize] = pointee.pointer_to(self.db, false);
        }
        operand
    }
}
