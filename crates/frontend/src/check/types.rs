//! Types, COMPILER_SPEC, Interned ids and arenas: a type is the id of its canonical key in the database's lock-free
//! pool, so two types are equal exactly when their ids are, and a key names other types by id. The error type and the
//! scalars are the pool's seeds, whose ids are constants, so asking a type for its scalar reads no pool.

use std::collections::{BTreeMap, BTreeSet};

use harness::intern::{NameId, TypeId, TypePool};
use harness::meter::{Owner, owner_enter};
use salsa::{HashEqLike, Lookup};

use super::generics::instance_function;
use super::names::type_member_find;
use super::scope_parameters::scope_name_shown;
use super::uses::Scratch;
use super::{Db, SignatureKind, VariantSignature, instance_symbol, path_named};
use crate::database::{
    self as queries, Declaration, Instance, declaration_name, declaration_signature, name_text, type_pool,
};
use crate::lang::{Lanes, Scalar};
use crate::syntax::NESTING_MAX;

/// A type as the checker holds it, its id in the database's `TypePool`. It has no order, since ids differ between
/// runs: what orders types orders their symbols.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Type(TypeId);

/// A list of types, a function type's parameters: the id of its first type and the list after it, interned in the pool
/// as a type is, so two lists are equal exactly when their ids are and lists that end alike share their end.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TypeList(TypeId);

/// What a type is, its canonical key. A declared type is its declaration, R-030; a pointer and a function type are
/// structural, equal when their parts are, and so are a tuple and a union written in place, R-253. `ListEnd`, `List`,
/// `Variant` and `VariantBare` are parts of a type, no types; every key is its node's bytes alone. `CFunction` is
/// `c_fn(fn(parameters) -> result)`, the address of a C function of that function type, R-201.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TypeKey {
    /// The type of what a diagnostic already reported; every operation over it is silent.
    Error,
    Scalar(Scalar),
    /// A built-in vector or square matrix, R-045.
    Lanes(Lanes),
    Named(Declaration),
    /// `*T`, or `*mut T` when `mutable`, R-047.
    Pointer {
        pointee: Type,
        mutable: bool,
    },
    /// `fn(parameters) -> result`, its parameters' names no part of it.
    Function {
        parameters: TypeList,
        result: Type,
    },
    CFunction(Type),
    /// `union { ... }` written in place, R-213: its variants in the order of their names, so no spelling differs.
    Union(TypeList),
    /// A variant of such a union with its payload.
    Variant {
        name: NameId,
        payload: Type,
    },
    VariantBare(NameId),
    ListEnd,
    List {
        first: Type,
        rest: TypeList,
    },
    /// `(A, B)`, a product without names, R-213, of two parts or more.
    Tuple(TypeList),
    /// A generic struct or union over its arguments, one for each of its parameters, R-051.
    Instance {
        declaration: Declaration,
        arguments: TypeList,
    },
    /// The compile time parameter at an index of the declaration whose signature names it: no type outside one.
    Parameter(u32),
    /// A `u64` compile time argument, its low word first, which stands beside types in an instance's arguments, R-051.
    Value([u32; 2]),
    /// A function passed to a `$step: fn(...)` parameter, the parameter's argument and its type in an instance: a type
    /// of no bytes with that function as its only value, R-053. The arguments of the function's instance have room for
    /// those of the functions around a literal.
    KnownFunction(Instance),
    /// `meta.storage(element, count)`, R-277: `count` is a `Value`, or a `Parameter` in a signature.
    Storage {
        element: Type,
        count: Type,
    },
    /// `T.Item`, the type its owner attaches as `name`, R-223, while the owner names a parameter: no type outside a
    /// signature.
    Member {
        owner: Type,
        name: NameId,
    },
}

/// The most parts a type an instantiation gives may have, itself included, so a generic declaration that instantiates
/// itself over an ever larger type ends in an error.
pub const TYPE_PARTS_MAX: usize = 256;

const _: () = assert!(size_of::<Type>() == 4);
const _: () = assert!(size_of::<TypeList>() == 4);
const _: () = assert!(size_of::<TypeKey>() == 12);

/// The pool of a database: the error type first, then each scalar in `Scalar::ALL`'s order, then the empty list.
pub fn type_pool_new() -> TypePool<TypeKey> {
    let scalars = Scalar::ALL.iter().map(|&scalar| TypeKey::Scalar(scalar));
    TypePool::new([TypeKey::Error].into_iter().chain(scalars).chain([TypeKey::ListEnd]))
}

/// The parts of a list that are read and replaced without a call to the allocator; few lists have more.
const FEW_PARTS: usize = 8;

impl TypeList {
    pub const EMPTY: TypeList = TypeList(TypeId(Scalar::ALL.len() as u32 + 1));

    pub fn of(db: Db<'_>, types: &[Type]) -> Self {
        let pool = type_pool(db);
        types.iter().rev().fold(Self::EMPTY, |rest, &first| Self(pool.intern(TypeKey::List { first, rest })))
    }

    /// As `Type::index`: equal lists have one.
    pub(crate) fn index(self) -> u32 {
        self.0.0
    }

    pub fn to_vec(self, db: Db<'_>) -> Vec<Type> {
        self.types(db).collect()
    }

    fn substitute(self, db: Db<'_>, arguments: &[Type]) -> Self {
        self.read(db, |parts| {
            let mut few = [Type::ERROR; FEW_PARTS];
            let made = parts.iter().map(|part| part.substitute(db, arguments));
            if parts.len() > FEW_PARTS {
                return Self::of(db, &made.collect::<Vec<Type>>());
            }
            few.iter_mut().zip(made).for_each(|(place, part)| *place = part);
            Self::of(db, &few[..parts.len()])
        })
    }

    /// Gives `read` the types of the list, without a call to the allocator where they are few.
    pub(super) fn read<Read, Given>(self, db: Db<'_>, read: Read) -> Given
    where
        Read: FnOnce(&[Type]) -> Given,
    {
        if self.types(db).nth(FEW_PARTS).is_some() {
            return read(&self.to_vec(db));
        }
        let mut few = [Type::ERROR; FEW_PARTS];
        let count = few.iter_mut().zip(self.types(db)).map(|(place, part)| *place = part).count();
        read(&few[..count])
    }

    /// The instance of a declaration over the list, which is copied only where no instance is over an equal one yet.
    pub(crate) fn instance_of(self, db: Db<'_>, declaration: Declaration) -> Instance {
        self.read(db, |arguments| {
            queries::salsa_ask(|| Instance::interned(db, declaration, ArgumentsRead { arguments }))
        })
    }

    pub fn types(self, db: Db<'_>) -> impl Iterator<Item = Type> + '_ {
        let mut list = self;
        std::iter::from_fn(move || {
            // Most lists are empty, and no read of the pool tells that.
            if list == Self::EMPTY {
                return None;
            }
            let TypeKey::List { first, rest } = *type_pool(db).key(list.0) else { return None };
            list = rest;
            Some(first)
        })
    }
}

/// The arguments that an instance is looked up by. The copy that a new one keeps counts as the layout's, which asks.
#[derive(Hash)]
struct ArgumentsRead<'list> {
    arguments: &'list [Type],
}

impl HashEqLike<ArgumentsRead<'_>> for Vec<Type> {
    fn eq(&self, looked_up: &ArgumentsRead<'_>) -> bool {
        self == looked_up.arguments
    }
}

impl Lookup<Vec<Type>> for ArgumentsRead<'_> {
    fn into_owned(self) -> Vec<Type> {
        let _owner = owner_enter(Owner::Layout);
        self.arguments.to_vec()
    }
}

impl Type {
    pub const ERROR: Type = Type(TypeId(0));

    pub const fn scalar(scalar: Scalar) -> Self {
        Self(TypeId(scalar as u32 + 1))
    }

    fn of(db: Db<'_>, key: TypeKey) -> Self {
        Self(type_pool(db).intern(key))
    }

    pub fn lanes(db: Db<'_>, lanes: Lanes) -> Self {
        Self::of(db, TypeKey::Lanes(lanes))
    }

    pub fn named(db: Db<'_>, declaration: Declaration) -> Self {
        Self::of(db, TypeKey::Named(declaration))
    }

    /// `*T` or `*mut T` over this type.
    pub fn pointer_to(self, db: Db<'_>, mutable: bool) -> Self {
        Self::of(db, TypeKey::Pointer { pointee: self, mutable })
    }

    pub fn function(db: Db<'_>, parameters: &[Type], result: Type) -> Self {
        Self::of(db, TypeKey::Function { parameters: TypeList::of(db, parameters), result })
    }

    /// `c_fn(function)`, the address of a C function of the function type `function`, R-201.
    pub fn c_function(db: Db<'_>, function: Type) -> Self {
        Self::of(db, TypeKey::CFunction(function))
    }

    /// A declared type: a generic one over its arguments, any other without.
    pub fn declared(db: Db<'_>, declaration: Declaration, arguments: &[Type]) -> Self {
        match arguments {
            [] => Self::named(db, declaration),
            arguments => Self::of(db, TypeKey::Instance { declaration, arguments: TypeList::of(db, arguments) }),
        }
    }

    pub fn tuple(db: Db<'_>, parts: &[Type]) -> Self {
        Self::of(db, TypeKey::Tuple(TypeList::of(db, parts)))
    }

    pub fn parameter(db: Db<'_>, index: u32) -> Self {
        Self::of(db, TypeKey::Parameter(index))
    }

    pub fn value(db: Db<'_>, value: u64) -> Self {
        Self::of(db, TypeKey::Value([value as u32, (value >> 32) as u32]))
    }

    pub fn known_function(db: Db<'_>, function: Instance) -> Self {
        Self::of(db, TypeKey::KnownFunction(function))
    }

    pub fn storage(db: Db<'_>, element: Type, count: Type) -> Self {
        Self::of(db, TypeKey::Storage { element, count })
    }

    /// The structural union of `variants`, whose names differ.
    pub fn union(db: Db<'_>, variants: &[VariantSignature]) -> Self {
        let mut sorted: Vec<&VariantSignature> = variants.iter().collect();
        sorted.sort_by_key(|variant| name_text(db, variant.name));
        let of = |variant: &VariantSignature| match variant.payload {
            Some(payload) => Self::of(db, TypeKey::Variant { name: variant.name, payload }),
            None => Self::of(db, TypeKey::VariantBare(variant.name)),
        };
        let parts: Vec<Type> = sorted.into_iter().map(of).collect();
        Self::of(db, TypeKey::Union(TypeList::of(db, &parts)))
    }

    /// The variants of a union written in place, `None` for any other type.
    pub fn union_variants(self, db: Db<'_>) -> Option<Vec<VariantSignature>> {
        let TypeKey::Union(variants) = *self.key(db) else { return None };
        let of = |variant: Type| match *variant.key(db) {
            TypeKey::Variant { name, payload } => VariantSignature { name, payload: Some(payload), implicit: false },
            TypeKey::VariantBare(name) => VariantSignature { name, payload: None, implicit: false },
            _ => panic!("a union's parts are its variants"),
        };
        Some(variants.types(db).map(of).collect())
    }

    /// `T.Item`: the type attached to `owner`, or the member itself while `owner` is generic; the error type for one
    /// the owner does not attach, which the caller reports.
    pub fn member(db: Db<'_>, owner: Type, name: NameId) -> Self {
        if owner.is_generic(db) {
            return Self::of(db, TypeKey::Member { owner, name });
        }
        type_member_find(db, owner, name_text(db, name)).unwrap_or(Self::ERROR)
    }

    pub fn key(self, db: Db<'_>) -> &TypeKey {
        type_pool(db).key(self.0)
    }

    /// The type's index in its pool: a key within one run, never an order.
    pub(crate) fn index(self) -> u32 {
        self.0.0
    }

    pub fn is_error(self) -> bool {
        self == Self::ERROR
    }

    /// Whether it is written over an error, `*Absent`, or is one.
    pub(super) fn holds_error(self, db: Db<'_>) -> bool {
        self.any_part(db, &|part| part.is_error())
    }

    /// Whether it is the error or a scalar, whose ids stand before every other and which no pool lookup says more of.
    const fn is_primitive(self) -> bool {
        self.0.0 as usize <= Scalar::ALL.len()
    }

    pub fn as_scalar(self) -> Option<Scalar> {
        Scalar::ALL.get((self.0.0 as usize).checked_sub(1)?).copied()
    }

    /// The scalar that a value of this type is: its own, or the base of a `distinct` number type, R-033.
    pub fn as_number(self, db: Db<'_>) -> Option<Scalar> {
        self.as_scalar().or_else(|| self.distinct_base(db)?.as_scalar())
    }

    /// The base of a `distinct` type, R-033.
    pub fn distinct_base(self, db: Db<'_>) -> Option<Type> {
        let SignatureKind::Distinct { base, .. } = declaration_signature(db, self.as_named(db)?).kind else {
            return None;
        };
        Some(base)
    }

    pub fn as_lanes(self, db: Db<'_>) -> Option<Lanes> {
        match *self.key(db) {
            TypeKey::Lanes(lanes) => Some(lanes),
            _ => None,
        }
    }

    /// The parts of a tuple, as the list they are kept in.
    pub(super) fn tuple_parts(self, db: Db<'_>) -> Option<TypeList> {
        let TypeKey::Tuple(parts) = *self.key(db) else { return None };
        Some(parts)
    }

    /// The parts of a tuple.
    pub fn as_tuple(self, db: Db<'_>) -> Option<Vec<Type>> {
        self.tuple_parts(db).map(|parts| parts.to_vec(db))
    }

    /// The type a pointer points to and whether the pointer is `*mut`.
    pub fn pointee(self, db: Db<'_>) -> Option<(Type, bool)> {
        if self.is_primitive() {
            return None;
        }
        match *self.key(db) {
            TypeKey::Pointer { pointee, mutable } => Some((pointee, mutable)),
            _ => None,
        }
    }

    pub fn is_pointer(self, db: Db<'_>) -> bool {
        self.pointee(db).is_some()
    }

    pub fn as_named(self, db: Db<'_>) -> Option<Declaration> {
        if self.is_primitive() {
            return None;
        }
        match *self.key(db) {
            TypeKey::Named(declaration) => Some(declaration),
            _ => None,
        }
    }

    /// A struct's or union's declaration and its arguments, none when it is not generic.
    pub fn as_declared(self, db: Db<'_>) -> Option<(Declaration, TypeList)> {
        if self.is_primitive() {
            return None;
        }
        match *self.key(db) {
            TypeKey::Named(declaration) => Some((declaration, TypeList::EMPTY)),
            TypeKey::Instance { declaration, arguments } => Some((declaration, arguments)),
            _ => None,
        }
    }

    /// The spelling an attachment names the type by, R-185: a scalar's or a declaration's name, empty for a type
    /// nothing attaches to.
    pub(super) fn owner(self, db: Db<'_>) -> &str {
        if let Some(scalar) = self.as_scalar() {
            return scalar.name();
        }
        self.as_declared(db).map_or("", |(declaration, _)| declaration_name(db, declaration))
    }

    /// A compile time argument's value, R-051.
    pub fn as_value(self, db: Db<'_>) -> Option<u64> {
        match *self.key(db) {
            TypeKey::Value([low, high]) => Some(u64::from(high) << 32 | u64::from(low)),
            _ => None,
        }
    }

    /// The types this one is written over, in order.
    pub(super) fn parts(self, db: Db<'_>) -> impl Iterator<Item = Type> {
        let (list, rest) = match *self.key(db) {
            TypeKey::Error
            | TypeKey::Scalar(_)
            | TypeKey::Lanes(_)
            | TypeKey::Named(_)
            | TypeKey::VariantBare(_)
            | TypeKey::Parameter(_)
            | TypeKey::Value(_) => (TypeList::EMPTY, [None; 2]),
            TypeKey::Union(variants) => (variants, [None; 2]),
            TypeKey::Variant { payload, .. } => (TypeList::EMPTY, [Some(payload), None]),
            TypeKey::Pointer { pointee, .. } => (TypeList::EMPTY, [Some(pointee), None]),
            TypeKey::Function { parameters, result } => (parameters, [Some(result), None]),
            TypeKey::CFunction(function) => (TypeList::EMPTY, [Some(function), None]),
            TypeKey::Instance { arguments: parts, .. } | TypeKey::Tuple(parts) => (parts, [None; 2]),
            TypeKey::KnownFunction(function) => (TypeList::of(db, function.arguments(db)), [None; 2]),
            TypeKey::Storage { element, count } => (TypeList::EMPTY, [Some(element), Some(count)]),
            TypeKey::Member { owner, .. } => (TypeList::EMPTY, [Some(owner), None]),
            TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
        };
        list.types(db).chain(rest.into_iter().flatten())
    }

    /// The type and all it is written over, outermost first, up to `TYPE_PARTS_MAX` and one more.
    pub(super) fn all_parts(self, db: Db<'_>) -> Vec<Type> {
        let mut found = vec![self];
        let mut next = 0;
        while next < found.len() && found.len() <= TYPE_PARTS_MAX {
            let parts = found[next].parts(db);
            found.extend(parts);
            next += 1;
        }
        found
    }

    /// Whether the type names a compile time parameter, as a generic signature's does.
    pub fn is_generic(self, db: Db<'_>) -> bool {
        self.any_part(db, &|part| matches!(part.key(db), TypeKey::Parameter(_)))
    }

    /// Whether the type is `part` or written over it.
    pub(crate) fn names(self, db: Db<'_>, part: Type) -> bool {
        self.any_part(db, &|other| other == part)
    }

    /// Whether the type or one that it is written over `is_wanted`. One of many parts, which may stand in it at each
    /// level twice, is looked at once.
    fn any_part(self, db: Db<'_>, is_wanted: &dyn Fn(Type) -> bool) -> bool {
        if let Some(is_found) = self.any_part_within(db, &mut { TYPE_PARTS_MAX }, is_wanted) {
            return is_found;
        }
        let mut met = BTreeSet::new();
        let mut open = vec![self];
        while let Some(part) = open.pop() {
            if is_wanted(part) {
                return true;
            }
            if met.insert(part.index()) {
                open.extend(part.parts(db));
            }
        }
        false
    }

    /// `any_part` by one look at each part, `None` once more than are `left`.
    fn any_part_within(self, db: Db<'_>, left: &mut usize, is_wanted: &dyn Fn(Type) -> bool) -> Option<bool> {
        *left = left.checked_sub(1)?;
        if is_wanted(self) {
            return Some(true);
        }
        for part in self.parts(db) {
            if part.any_part_within(db, left, is_wanted)? {
                return Some(true);
            }
        }
        Some(false)
    }

    /// Calls `visit` with the type and all it is written over, each before its own parts, up to `TYPE_PARTS_MAX` and one
    /// more.
    pub(crate) fn parts_visit(self, db: Db<'_>, visit: &mut dyn FnMut(Type)) {
        self.parts_visit_within(db, &mut (TYPE_PARTS_MAX + 1), visit);
    }

    fn parts_visit_within(self, db: Db<'_>, left: &mut usize, visit: &mut dyn FnMut(Type)) {
        if *left == 0 {
            return;
        }
        *left -= 1;
        visit(self);
        for part in self.parts(db) {
            part.parts_visit_within(db, left, visit);
        }
    }

    /// How many types nest in the type under one another, `limit` for as many or more.
    pub(crate) fn nesting(self, db: Db<'_>, limit: usize) -> usize {
        self.nesting_within(db, limit, &mut { TYPE_PARTS_MAX }).unwrap_or_else(|| self.nesting_by_level(db, limit))
    }

    /// `nesting` by one look at each part, `None` once more than are `left`, as one type over itself twice at each
    /// level has.
    fn nesting_within(self, db: Db<'_>, limit: usize, left: &mut usize) -> Option<usize> {
        let mut nesting = 0;
        for part in self.parts(db) {
            if nesting == limit {
                break;
            }
            *left = left.checked_sub(1)?;
            nesting = nesting.max(1 + part.nesting_within(db, limit - 1, left)?);
        }
        Some(nesting)
    }

    /// `nesting` level by level, each level's types looked at once.
    fn nesting_by_level(self, db: Db<'_>, limit: usize) -> usize {
        let mut level = vec![self];
        for nesting in 0..limit {
            level = level.iter().flat_map(|written| written.parts(db)).collect();
            level.sort_unstable_by_key(|written| written.index());
            level.dedup();
            if level.is_empty() {
                return nesting;
            }
        }
        limit
    }

    /// Whether the type nests types deeper than `depth`.
    pub(crate) fn nests_past(self, db: Db<'_>, depth: usize) -> bool {
        self.nesting(db, depth + 1) > depth
    }

    /// Whether type constructors nest in the type deeper than `depth`, R-311: a pointer, an array and `?` are no level
    /// of their own. A type of more levels of any kind than `TYPE_PARTS_MAX` is too deep, since no program writes it.
    pub(crate) fn nests_constructors_past(self, db: Db<'_>, depth: usize) -> bool {
        if !self.nests_past(db, depth) {
            return false;
        }
        if self.nests_past(db, TYPE_PARTS_MAX) {
            return true;
        }
        let mut level = vec![self];
        for _ in 0..=depth {
            level = Self::outermost_constructed(db, level);
            if level.is_empty() {
                return false;
            }
            level = level.iter().flat_map(|constructed| constructed.parts(db)).collect();
        }
        true
    }

    /// The instances of type constructors that the types are written over, or are, within no other instance.
    fn outermost_constructed(db: Db<'_>, mut open: Vec<Type>) -> Vec<Type> {
        let mut met = BTreeSet::new();
        let mut constructed = Vec::new();
        while let Some(written) = open.pop() {
            if !met.insert(written.index()) {
                continue;
            }
            let is_instance = matches!(written.key(db), TypeKey::Instance { .. });
            if is_instance && written.optional_payload(db).is_none() {
                constructed.push(written);
            } else {
                open.extend(written.parts(db));
            }
        }
        constructed
    }

    /// Whether the type has more parts than an instantiation may give.
    pub fn is_too_large(self, db: Db<'_>) -> bool {
        let mut parts = 0;
        self.parts_visit(db, &mut |_| parts += 1);
        parts > TYPE_PARTS_MAX
    }

    /// The type with each parameter replaced by its argument; a parameter without one stays.
    pub fn substitute(self, db: Db<'_>, arguments: &[Type]) -> Self {
        if arguments.is_empty() {
            return self;
        }
        let of = |part: Type| part.substitute(db, arguments);
        let list = |parts: TypeList| parts.substitute(db, arguments);
        match *self.key(db) {
            TypeKey::Error
            | TypeKey::Scalar(_)
            | TypeKey::Lanes(_)
            | TypeKey::Named(_)
            | TypeKey::VariantBare(_)
            | TypeKey::Value(_)
            | TypeKey::KnownFunction(_) => self,
            TypeKey::Union(variants) => Self::of(db, TypeKey::Union(list(variants))),
            TypeKey::Variant { name, payload } => Self::of(db, TypeKey::Variant { name, payload: of(payload) }),
            TypeKey::Parameter(index) => arguments.get(index as usize).copied().unwrap_or(self),
            TypeKey::Pointer { pointee, mutable } => of(pointee).pointer_to(db, mutable),
            TypeKey::Function { parameters, result } => {
                Self::of(db, TypeKey::Function { parameters: list(parameters), result: of(result) })
            }
            TypeKey::CFunction(function) => Self::c_function(db, of(function)),
            TypeKey::Tuple(parts) => Self::of(db, TypeKey::Tuple(list(parts))),
            TypeKey::Instance { declaration, arguments } => {
                Self::of(db, TypeKey::Instance { declaration, arguments: list(arguments) })
            }
            TypeKey::Storage { element, count } => Self::storage(db, of(element), of(count)),
            TypeKey::Member { owner, name } => Self::member(db, of(owner), name),
            TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
        }
    }

    /// The type with each parameter that is `bound` replaced and every other left.
    pub(super) fn substitute_bound(self, db: Db<'_>, bound: &[Option<Type>]) -> Self {
        if !self.is_generic(db) || bound.iter().all(Option::is_none) {
            return self;
        }
        let argument =
            |(index, known): (usize, &Option<Type>)| known.unwrap_or_else(|| Self::parameter(db, index as u32));
        let arguments: Scratch<Type> = bound.iter().enumerate().map(argument).collect();
        self.substitute(db, &arguments)
    }

    /// Whether `given` is this type once each of its parameters is `bound`, binding those that are not yet: R-051's
    /// binding of `$T` from an argument's type, by equality.
    pub fn bind(self, db: Db<'_>, given: Type, bound: &mut [Option<Type>]) -> bool {
        if let TypeKey::Parameter(index) = *self.key(db) {
            return match bound.get_mut(index as usize) {
                Some(slot) => *slot.get_or_insert(given) == given,
                None => false,
            };
        }
        if let TypeKey::Member { .. } = self.key(db) {
            let wanted = self.substitute_bound(db, bound);
            // An argument before the one that binds the member's owner.
            if wanted.is_generic(db) {
                harness::not_supported("P5");
            }
            return wanted.is_error() || wanted == given;
        }
        if self == given {
            return true;
        }
        let same_outermost = match (self.key(db), given.key(db)) {
            (TypeKey::Pointer { mutable: left, .. }, TypeKey::Pointer { mutable: right, .. }) => left == right,
            (TypeKey::Function { parameters: left, .. }, TypeKey::Function { parameters: right, .. }) => {
                left.types(db).count() == right.types(db).count()
            }
            (TypeKey::Instance { declaration: left, .. }, TypeKey::Instance { declaration: right, .. }) => {
                left == right
            }
            (TypeKey::Tuple(left), TypeKey::Tuple(right)) => left.types(db).count() == right.types(db).count(),
            (TypeKey::Storage { .. }, TypeKey::Storage { .. }) => true,
            (TypeKey::CFunction(_), TypeKey::CFunction(_)) => true,
            (TypeKey::Union(left), TypeKey::Union(right)) => left.types(db).count() == right.types(db).count(),
            (TypeKey::Variant { name: left, .. }, TypeKey::Variant { name: right, .. }) => left == right,
            _ => false,
        };
        same_outermost && self.parts(db).zip(given.parts(db)).all(|(part, given)| part.bind(db, given, bound))
    }

    /// Binds the parameters that nothing bound yet from what of `given` stands in their places, whatever its other parts
    /// are: a function's result under the type its place wants, which the value then converts into, R-120.
    pub fn bind_open(self, db: Db<'_>, given: Type, bound: &mut [Option<Type>]) {
        if let TypeKey::Parameter(index) = *self.key(db) {
            if let Some(slot @ None) = bound.get_mut(index as usize) {
                *slot = Some(given);
            }
            return;
        }
        if let (Some((left, own)), Some((right, others))) = (self.as_declared(db), given.as_declared(db))
            && left == right
        {
            for (part, given) in own.types(db).zip(others.types(db)) {
                part.bind_open(db, given, bound);
            }
        }
    }

    /// A function type's parameters and result.
    pub fn as_function(self, db: Db<'_>) -> Option<(TypeList, Type)> {
        match *self.key(db) {
            TypeKey::Function { parameters, result } => Some((parameters, result)),
            _ => None,
        }
    }

    /// The function type of the C function whose address a `c_fn` is, R-201.
    pub fn as_c_function(self, db: Db<'_>) -> Option<Type> {
        let TypeKey::CFunction(function) = *self.key(db) else { return None };
        Some(function)
    }

    /// The function a `$` parameter has as its argument.
    pub fn as_known_function(self, db: Db<'_>) -> Option<Instance> {
        match *self.key(db) {
            TypeKey::KnownFunction(function) => Some(function),
            _ => None,
        }
    }

    /// The type a function known at compile time has as a value at run time, any other type itself.
    pub(super) fn at_run_time(self, db: Db<'_>) -> Type {
        let Some(known) = self.as_known_function(db) else { return self };
        match instance_function(db, known) {
            Some(function) if !function.result.is_error() && !function.parameters.contains(&Self::ERROR) => {
                Self::function(db, &function.parameters, function.result)
            }
            _ => Self::ERROR,
        }
    }

    pub fn is_float(self) -> bool {
        self.as_scalar().is_some_and(Scalar::is_float)
    }

    /// Whether the type is `char`, R-108.
    pub fn is_character(self, db: Db<'_>) -> bool {
        self.as_named(db).is_some_and(|named| queries::language_item(db, "char") == Some(named))
    }

    /// Whether the type is the `option` item over a pointer or a `c_fn`, whose `.none` is the null address, R-254. Over
    /// a function value it carries a tag, as every other optional does.
    pub fn is_optional_pointer(self, db: Db<'_>) -> bool {
        self.optional_payload(db).is_some_and(|payload| payload.is_address(db))
    }

    /// Whether a value of the type is one address, that of a value or of a C function, and never the null one.
    pub fn is_address(self, db: Db<'_>) -> bool {
        matches!(self.key(db), TypeKey::Pointer { .. } | TypeKey::CFunction(_))
    }

    /// The `T` of a `?T`, the `option` item over it, R-120; `None` for any other type.
    pub fn optional_payload(self, db: Db<'_>) -> Option<Type> {
        let TypeKey::Instance { declaration, arguments } = self.key(db) else { return None };
        if queries::language_item(db, "option") != Some(*declaration) {
            return None;
        }
        match arguments.to_vec(db).as_slice() {
            [payload] => Some(*payload),
            _ => None,
        }
    }

    /// Whether this is a union without variants, R-060: no value has it, so evaluating an expression of it ends the
    /// path, and it stands where any type is wanted.
    pub fn is_never(self, db: Db<'_>) -> bool {
        if self.is_primitive() {
            return false;
        }
        if let TypeKey::Union(variants) = *self.key(db) {
            return variants == TypeList::EMPTY;
        }
        self.as_named(db).is_some_and(|declaration| {
            matches!(&declaration_signature(db, declaration).kind, SignatureKind::Union(variants) if variants.is_empty())
        })
    }

    /// Whether a value of this type widens into `to` by R-031's rule: both number scalars, `to` holding every value.
    /// A place that wants `to` takes it. In `uses.rs`, `operands_join` joins two operands by it, and `fits_find` holds
    /// R-282's second tier.
    pub fn widens_to(self, to: Type) -> bool {
        self.as_scalar().zip(to.as_scalar()).is_some_and(|(from, to)| from.widens_to(to))
    }

    /// Whether a value of this type passes as `to` without a call or a read, R-279: the same type, one it narrows to,
    /// one it widens to, or a tuple of as many parts, each of which does.
    pub fn converts_to(self, db: Db<'_>, to: Type) -> bool {
        if self == to || self.widens_to(to) || self.narrows_to(db, to) {
            return true;
        }
        let Some(parts) = self.tuple_parts_beside(db, to) else { return false };
        let mut open: Vec<(Type, Type)> = parts.collect();
        let mut met = BTreeSet::new();
        while let Some((from, to)) = open.pop() {
            if from == to || from.widens_to(to) || from.narrows_to(db, to) || !met.insert((from.index(), to.index())) {
                continue;
            }
            let Some(parts) = from.tuple_parts_beside(db, to) else { return false };
            open.extend(parts);
        }
        true
    }

    /// Each part of a tuple beside that of another of as many, `None` for any other two types.
    fn tuple_parts_beside(self, db: Db<'_>, other: Type) -> Option<impl Iterator<Item = (Type, Type)>> {
        let (TypeKey::Tuple(parts), TypeKey::Tuple(others)) = (self.key(db), other.key(db)) else { return None };
        let has_as_many = parts.types(db).count() == others.types(db).count();
        has_as_many.then(|| parts.types(db).zip(others.types(db)))
    }

    /// Whether this is a pointer and `to` what reading it gives, R-283: the `T` it points to.
    pub fn reads_as(self, db: Db<'_>, to: Type) -> bool {
        self.pointee(db).is_some_and(|(pointee, _)| pointee == to)
    }

    /// Whether a value of this type stands where a `to` is wanted by any implicit conversion of a call's argument,
    /// R-282: none, `*mut T` as `*T`, a pointer read, a number widened, a tuple part by part, a pointer's pointee too,
    /// or `noreturn` as any type.
    pub fn passes_as(self, db: Db<'_>, to: Type) -> bool {
        self.converts_to(db, to)
            || self.pointee(db).is_some_and(|(pointee, _)| pointee == to || pointee.widens_to(to))
            || self.is_never(db)
    }

    /// What this type passes as without code, R-047, R-283: `*T` for a `*mut T`, `Slice(*T)` for a `Slice(*mut T)`.
    pub fn narrowed(self, db: Db<'_>) -> Option<Type> {
        match *self.key(db) {
            TypeKey::Pointer { pointee, mutable: true } => Some(pointee.pointer_to(db, false)),
            TypeKey::Instance { declaration, arguments }
                if queries::language_item(db, "slice") == Some(declaration) =>
            {
                let pointer = arguments.types(db).next()?;
                Some(Self::declared(db, declaration, &[pointer.narrowed(db)?]))
            }
            _ => None,
        }
    }

    /// What a value of this type stands as without a conversion of its bits, R-283: itself, narrowed, or read through
    /// its pointer.
    pub(super) fn readings(self, db: Db<'_>) -> impl Iterator<Item = Type> {
        let pointee = self.pointee(db).map(|(pointee, _)| pointee);
        [Some(self), self.narrowed(db), pointee].into_iter().flatten()
    }

    /// Whether this narrows to `to`.
    pub fn narrows_to(self, db: Db<'_>, to: Type) -> bool {
        self.narrowed(db) == Some(to)
    }
}

/// What `type_text` has still to write, the next part last.
enum TypePart {
    Text(&'static str),
    /// The name of a type attached to the one before it, with its `.`.
    Member(NameId),
    /// A type under so many others.
    Type(Type, u32),
}
const _: () = assert!(size_of::<TypePart>() == 24);

/// Has `types` written next, first to last with commas between them.
fn type_list_push(parts: &mut Vec<TypePart>, types: &[Type], depth: u32) {
    for (index, &written) in types.iter().enumerate().rev() {
        parts.push(TypePart::Type(written, depth));
        if index > 0 {
            parts.push(TypePart::Text(", "));
        }
    }
}

/// How the names in a type are written. Where `numbers_repeated`, a type that is written over others is written once and
/// by its number where it stands again, `&1` for the first of them.
pub(crate) struct NameWriting<'writing> {
    pub(crate) declared: &'writing dyn Fn(Declaration) -> String,
    /// A function known at compile time.
    pub(crate) function: &'writing dyn Fn(Instance) -> String,
    pub(crate) numbers_repeated: bool,
}

/// The type as it is written, its names as `names` writes them, and `...` for what stands under `depth_max` others: a
/// body infers a pointer to a pointer deeper than a program writes one, so nothing here recurses.
pub(crate) fn type_text(db: Db<'_>, written: Type, depth_max: u32, names: &NameWriting<'_>) -> String {
    let mut text = String::new();
    let mut parts = vec![TypePart::Type(written, 0)];
    let mut numbers: BTreeMap<u32, usize> = BTreeMap::new();
    while let Some(part) = parts.pop() {
        let (written, depth) = match part {
            TypePart::Text(part) => {
                text.push_str(part);
                continue;
            }
            TypePart::Member(name) => {
                text.push('.');
                text.push_str(name_text(db, name));
                continue;
            }
            TypePart::Type(_, depth) if depth >= depth_max => {
                text.push_str("...");
                continue;
            }
            TypePart::Type(written, depth) => (written, depth + 1),
        };
        if names.numbers_repeated && written.parts(db).next().is_some() {
            let next = numbers.len() + 1;
            let number = *numbers.entry(written.index()).or_insert(next);
            if number < next {
                text.push_str(&format!("&{number}"));
                continue;
            }
        }
        match written.key(db) {
            TypeKey::Error => text.push_str("{error}"),
            TypeKey::Scalar(scalar) => text.push_str(scalar.name()),
            TypeKey::Lanes(lanes) => text.push_str(&lanes.to_string()),
            TypeKey::Named(declaration) => text.push_str(&(names.declared)(*declaration)),
            TypeKey::Pointer { pointee, mutable } => {
                text.push_str(if *mutable { "*mut " } else { "*" });
                parts.push(TypePart::Type(*pointee, depth));
            }
            TypeKey::Function { parameters, result } => {
                text.push_str("fn(");
                parts.extend([TypePart::Type(*result, depth), TypePart::Text(") -> ")]);
                type_list_push(&mut parts, &parameters.to_vec(db), depth);
            }
            TypeKey::CFunction(function) => {
                text.push_str("c_fn(");
                parts.extend([TypePart::Text(")"), TypePart::Type(*function, depth)]);
            }
            TypeKey::Instance { declaration, arguments } => {
                text.push_str(&(names.declared)(*declaration));
                text.push('(');
                parts.push(TypePart::Text(")"));
                type_list_push(&mut parts, &arguments.to_vec(db), depth);
            }
            TypeKey::Union(variants) if *variants == TypeList::EMPTY => text.push_str("union {}"),
            TypeKey::Union(variants) => {
                text.push_str("union {");
                parts.push(TypePart::Text(" }"));
                for variant in variants.to_vec(db).into_iter().rev() {
                    parts.extend([TypePart::Type(variant, depth), TypePart::Text(" ")]);
                }
            }
            TypeKey::Variant { name, payload } => {
                text.push_str(name_text(db, *name));
                text.push_str(": ");
                parts.extend([TypePart::Text(";"), TypePart::Type(*payload, depth)]);
            }
            TypeKey::VariantBare(name) => {
                text.push_str(name_text(db, *name));
                text.push(';');
            }
            TypeKey::Tuple(tuple_parts) => {
                text.push('(');
                parts.push(TypePart::Text(")"));
                type_list_push(&mut parts, &tuple_parts.to_vec(db), depth);
            }
            TypeKey::Parameter(index) => text.push_str(&format!("${index}")),
            TypeKey::Value(_) => text.push_str(&written.as_value(db).unwrap_or_default().to_string()),
            TypeKey::KnownFunction(function) => text.push_str(&(names.function)(*function)),
            TypeKey::Storage { element, count } => {
                text.push_str("meta.storage(");
                parts.push(TypePart::Text(")"));
                type_list_push(&mut parts, &[*element, *count], depth);
            }
            TypeKey::Member { owner, name } => {
                parts.extend([TypePart::Member(*name), TypePart::Type(*owner, depth)]);
            }
            TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
        }
    }
    text
}

/// The type as a diagnostic writes it: `u8`, `*mut u8`, `String`. Past the depth a program may write, `NESTING_MAX`,
/// it is cut with `...`.
pub fn type_name(db: Db<'_>, written: Type) -> String {
    type_name_shown(db, written, levels_shown(db, written))
}

/// Under how many others a type's parts are written where it is shown: any that a program may write.
pub(crate) fn levels_shown(db: Db<'_>, written: Type) -> u32 {
    levels_named(db, written).max(NESTED_NAMES_SHOWN)
}

/// How many levels of a type, `NESTING_MAX` at most, have no more than `TYPE_PARTS_MAX` parts together: one written
/// over another twice at each level has more parts than any text holds.
fn levels_named(db: Db<'_>, written: Type) -> u32 {
    let mut all_parts = 0;
    written.parts_visit(db, &mut |_| all_parts += 1);
    if all_parts <= TYPE_PARTS_MAX {
        return NESTING_MAX;
    }
    let mut level = vec![written];
    let mut parts = 1;
    for levels in 1..NESTING_MAX {
        level = level.iter().flat_map(|part| part.parts(db)).collect();
        parts += level.len();
        if parts > TYPE_PARTS_MAX {
            return levels;
        }
    }
    NESTING_MAX
}

/// How many types under one another a message writes of one that nests without end.
pub(super) const NESTED_NAMES_SHOWN: u32 = 4;

/// `type_name`, with `...` for what stands under `depth_max` others.
pub(super) fn type_name_shown(db: Db<'_>, written: Type, depth_max: u32) -> String {
    let declared = |declaration: Declaration| {
        let (name, file) = (declaration_name(db, declaration), declaration.file(db));
        // The file under other arguments declares another type of this name, R-229.
        if file.is_instance() { format!("{}.{name}", scope_name_shown(db, file)) } else { name.to_owned() }
    };
    let function = |known: Instance| declared(known.declaration(db));
    let names = NameWriting { declared: &declared, function: &function, numbers_repeated: false };
    type_text(db, written, depth_max, &names)
}

/// The type as a stable symbol writes it, R-025: a declared type by its scope path, `language.core.String`, one of the
/// language's own that `language/core` declares, `void` and `noreturn`, R-210, by its name alone, and whole, since two types
/// have two symbols: one of more than `TYPE_PARTS_MAX` parts, which may double at each level, has the repeated ones by
/// their numbers.
pub fn type_symbol(db: Db<'_>, written: Type) -> String {
    let declared = |declaration: Declaration| {
        let name = declaration_name(db, declaration);
        match ["void", "noreturn"].iter().any(|item| queries::language_item(db, item) == Some(declaration)) {
            true => name.to_owned(),
            false => path_named(db, declaration, name),
        }
    };
    let function = |known: Instance| instance_symbol(db, known);
    let numbers_repeated = written.is_too_large(db);
    type_text(db, written, u32::MAX, &NameWriting { declared: &declared, function: &function, numbers_repeated })
}

/// The type of a `.count` on the program's target, as wide as its pointers, R-012.
pub(crate) fn count_type(db: Db<'_>) -> Type {
    Type::scalar(if queries::target(db).pointer_bytes() == 4 { Scalar::U32 } else { Scalar::U64 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{Database, shaders_refused};
    use crate::loader::{Layout, Library};

    fn database() -> Database {
        Database::new(
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: "/project".into() },
            1,
            shaders_refused,
        )
    }

    #[test]
    fn seeds_are_the_constants() {
        let db = database();
        assert_eq!(Type::ERROR.key(&db), &TypeKey::Error);
        assert_eq!(Type::ERROR.as_scalar(), None);
        for &scalar in Scalar::ALL {
            assert_eq!(Type::scalar(scalar).key(&db), &TypeKey::Scalar(scalar));
            assert_eq!(Type::scalar(scalar).as_scalar(), Some(scalar));
        }
        assert_eq!(Type::scalar(Scalar::U8).pointer_to(&db, false).as_scalar(), None);
    }

    #[test]
    fn a_type_names_its_outermost_part_first() {
        let db = database();
        let byte = Type::scalar(Scalar::U8);
        assert_eq!(type_name(&db, byte.pointer_to(&db, false).pointer_to(&db, true)), "*mut *u8");
        assert_eq!(type_name(&db, byte.pointer_to(&db, true).pointer_to(&db, false)), "**mut u8");
        let function = Type::function(&db, &[byte, byte.pointer_to(&db, true)], Type::scalar(Scalar::B8));
        assert_eq!(type_name(&db, function), "fn(u8, *mut u8) -> b8");
    }

    #[test]
    fn structural_types_are_equal_by_their_parts() {
        let db = database();
        let byte = Type::scalar(Scalar::U8);
        assert_eq!(byte.pointer_to(&db, true), byte.pointer_to(&db, true));
        assert_ne!(byte.pointer_to(&db, true), byte.pointer_to(&db, false));
        assert_eq!(byte.pointer_to(&db, true).pointee(&db), Some((byte, true)));
        let function = |result| Type::function(&db, &[byte], result);
        assert_eq!(function(byte), function(byte));
        assert_ne!(function(byte), function(Type::scalar(Scalar::S8)));
        let (parameters, result) = function(byte).as_function(&db).expect("a function type");
        assert_eq!((parameters.types(&db).collect::<Vec<Type>>(), result), (vec![byte], byte));
    }

    #[test]
    fn a_list_holds_its_types_in_order_and_equal_lists_take_no_second_node() {
        let db = database();
        assert_eq!(TypeList::EMPTY, TypeList::of(&db, &[]));
        assert_eq!(TypeList::EMPTY.types(&db).count(), 0);
        let (byte, word) = (Type::scalar(Scalar::U8), Type::scalar(Scalar::U64));
        let list = TypeList::of(&db, &[byte, word, word]);
        assert_eq!(list.types(&db).collect::<Vec<Type>>(), [byte, word, word]);
        let count = type_pool(&db).type_count();
        assert_eq!(TypeList::of(&db, &[byte, word, word]), list);
        assert_eq!(TypeList::of(&db, &[word, word]).types(&db).collect::<Vec<Type>>(), [word, word]);
        assert_eq!(type_pool(&db).type_count(), count, "a list and its ends are interned once");
        assert_ne!(TypeList::of(&db, &[word, byte, word]), list);
    }

    #[test]
    fn only_a_writing_pointer_narrows_and_only_to_its_reading_one() {
        let db = database();
        let byte = Type::scalar(Scalar::U8);
        let (reading, writing) = (byte.pointer_to(&db, false), byte.pointer_to(&db, true));
        assert!(writing.narrows_to(&db, reading));
        assert!(!reading.narrows_to(&db, writing) && !writing.narrows_to(&db, writing));
        assert!(!writing.pointer_to(&db, true).narrows_to(&db, reading.pointer_to(&db, false)));
    }

    #[test]
    fn a_pointer_passes_as_its_reading_one_its_pointee_and_what_that_widens_into() {
        let db = database();
        let (byte, wide) = (Type::scalar(Scalar::U8), Type::scalar(Scalar::U64));
        let (reading, writing) = (byte.pointer_to(&db, false), byte.pointer_to(&db, true));
        for to in [reading, writing, byte, wide] {
            assert!(writing.passes_as(&db, to));
        }
        assert!(writing.reads_as(&db, byte) && !writing.reads_as(&db, wide) && !byte.reads_as(&db, byte));
        assert!(!reading.passes_as(&db, writing) && !byte.passes_as(&db, reading));
        assert!(!wide.pointer_to(&db, false).passes_as(&db, byte), "nothing narrows");
        assert!(!writing.pointer_to(&db, false).passes_as(&db, byte), "one level is read");
    }
}
