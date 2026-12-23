//! Types, COMPILER_SPEC, Interned ids and arenas: a type is the id of its canonical key in the database's lock-free
//! pool, so two types are equal exactly when their ids are, and a key names other types by id. The error type and the
//! scalars are the pool's seeds, whose ids are constants, so asking a type for its scalar reads no pool.

use harness::intern::{TypeId, TypePool};

use super::{Db, SignatureKind, declaration_path};
use crate::database::{self as queries, Declaration, declaration_name, declaration_signature, type_pool};
use crate::lang::Scalar;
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
/// structural, equal when their parts are. The last two keys are lists, no types; every key is its node's bytes alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TypeKey {
    /// The type of what a diagnostic already reported; every operation over it is silent.
    Error,
    Scalar(Scalar),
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
    ListEnd,
    List {
        first: Type,
        rest: TypeList,
    },
}

const _: () = assert!(size_of::<Type>() == 4);
const _: () = assert!(size_of::<TypeList>() == 4);
const _: () = assert!(size_of::<TypeKey>() == 12);

/// The pool of a database: the error type first, then each scalar in `Scalar::ALL`'s order, then the empty list.
pub fn type_pool_new() -> TypePool<TypeKey> {
    let scalars = Scalar::ALL.iter().map(|&scalar| TypeKey::Scalar(scalar));
    TypePool::new([TypeKey::Error].into_iter().chain(scalars).chain([TypeKey::ListEnd]))
}

impl TypeList {
    pub const EMPTY: TypeList = TypeList(TypeId(Scalar::ALL.len() as u32 + 1));

    pub fn of(db: Db<'_>, types: &[Type]) -> Self {
        let pool = type_pool(db);
        types.iter().rev().fold(Self::EMPTY, |rest, &first| Self(pool.intern(TypeKey::List { first, rest })))
    }

    pub fn types(self, db: Db<'_>) -> impl Iterator<Item = Type> + '_ {
        let mut list = self;
        std::iter::from_fn(move || match *type_pool(db).key(list.0) {
            TypeKey::List { first, rest } => {
                list = rest;
                Some(first)
            }
            _ => None,
        })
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

    pub fn key(self, db: Db<'_>) -> &TypeKey {
        type_pool(db).key(self.0)
    }

    pub fn is_error(self) -> bool {
        self == Self::ERROR
    }

    pub fn as_scalar(self) -> Option<Scalar> {
        Scalar::ALL.get((self.0.0 as usize).checked_sub(1)?).copied()
    }

    /// The type a pointer points to and whether the pointer is `*mut`.
    pub fn pointee(self, db: Db<'_>) -> Option<(Type, bool)> {
        match *self.key(db) {
            TypeKey::Pointer { pointee, mutable } => Some((pointee, mutable)),
            _ => None,
        }
    }

    pub fn is_pointer(self, db: Db<'_>) -> bool {
        self.pointee(db).is_some()
    }

    pub fn as_named(self, db: Db<'_>) -> Option<Declaration> {
        match *self.key(db) {
            TypeKey::Named(declaration) => Some(declaration),
            _ => None,
        }
    }

    /// A function type's parameters and result.
    pub fn as_function(self, db: Db<'_>) -> Option<(TypeList, Type)> {
        match *self.key(db) {
            TypeKey::Function { parameters, result } => Some((parameters, result)),
            _ => None,
        }
    }

    pub fn is_float(self) -> bool {
        self.as_scalar().is_some_and(Scalar::is_float)
    }

    /// Whether this is a union without variants, R-060: no value has it, so evaluating an expression of it ends the
    /// path, and it stands where any type is wanted.
    pub fn is_never(self, db: Db<'_>) -> bool {
        self.as_named(db).is_some_and(|declaration| {
            matches!(&declaration_signature(db, declaration).kind, SignatureKind::Union(variants) if variants.is_empty())
        })
    }

    /// Whether a value of this type widens into `to` by R-031's rule: both number scalars, `to` holding every value.
    /// The checker takes no widening yet; a place that would is P2's, with R-031's join and R-282's second tier.
    pub fn widens_to(self, to: Type) -> bool {
        self.as_scalar().zip(to.as_scalar()).is_some_and(|(from, to)| from.widens_to(to))
    }

    /// Whether this is a pointer and `to` what reading it gives, R-283: the `T` it points to.
    pub fn reads_as(self, db: Db<'_>, to: Type) -> bool {
        self.pointee(db).is_some_and(|(pointee, _)| pointee == to)
    }

    /// Whether a value of this type stands where a `to` is wanted by any implicit conversion of a call's argument,
    /// R-282: none, `*mut T` as `*T`, a pointer read, a number widened, a pointer's pointee too, or `noreturn` as any
    /// type.
    pub fn passes_as(self, db: Db<'_>, to: Type) -> bool {
        let widens = |from: Type| from == to || from.widens_to(to);
        widens(self)
            || self.narrows_to(db, to)
            || self.pointee(db).is_some_and(|(pointee, _)| widens(pointee))
            || self.is_never(db)
    }

    /// Whether this is `*mut T` and `to` the `*T` it passes as without code, R-047, R-283.
    pub fn narrows_to(self, db: Db<'_>, to: Type) -> bool {
        let pointers = self.pointee(db).zip(to.pointee(db));
        pointers.is_some_and(|((from, from_mutable), (to, to_mutable))| from == to && from_mutable && !to_mutable)
    }
}

/// What `type_text` has still to write, the next part last.
enum TypePart {
    Text(&'static str),
    /// A type under so many others.
    Type(Type, u32),
}

/// The type as it is written, a declared type as `declared` writes it, and `...` for what stands under `depth_max`
/// others: a body infers a pointer to a pointer deeper than a program writes one, so nothing here recurses.
fn type_text(db: Db<'_>, written: Type, depth_max: u32, declared: &dyn Fn(Declaration) -> String) -> String {
    let mut text = String::new();
    let mut parts = vec![TypePart::Type(written, 0)];
    while let Some(part) = parts.pop() {
        let (written, depth) = match part {
            TypePart::Text(part) => {
                text.push_str(part);
                continue;
            }
            TypePart::Type(_, depth) if depth >= depth_max => {
                text.push_str("...");
                continue;
            }
            TypePart::Type(written, depth) => (written, depth + 1),
        };
        match written.key(db) {
            TypeKey::Error => text.push_str("{error}"),
            TypeKey::Scalar(scalar) => text.push_str(scalar.name()),
            TypeKey::Named(declaration) => text.push_str(&declared(*declaration)),
            TypeKey::Pointer { pointee, mutable } => {
                text.push_str(if *mutable { "*mut " } else { "*" });
                parts.push(TypePart::Type(*pointee, depth));
            }
            TypeKey::Function { parameters, result } => {
                text.push_str("fn(");
                parts.extend([TypePart::Type(*result, depth), TypePart::Text(") -> ")]);
                let parameters: Vec<Type> = parameters.types(db).collect();
                for (index, &parameter) in parameters.iter().enumerate().rev() {
                    parts.push(TypePart::Type(parameter, depth));
                    if index > 0 {
                        parts.push(TypePart::Text(", "));
                    }
                }
            }
            TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
        }
    }
    text
}

/// The type as a diagnostic writes it: `u8`, `*mut u8`, `String`. Past the depth a program may write, `NESTING_MAX`,
/// it is cut with `...`.
pub fn type_name(db: Db<'_>, written: Type) -> String {
    type_text(db, written, NESTING_MAX, &|declaration| declaration_name(db, declaration).to_owned())
}

/// The type as a stable symbol writes it, R-025: a declared type by its scope path, `std.core.String`, one of the
/// language's own that `std/core` declares, `void` and `noreturn`, R-210, by its name alone, and whole, since two types
/// have two symbols.
pub fn type_symbol(db: Db<'_>, written: Type) -> String {
    type_text(db, written, u32::MAX, &|declaration| {
        let items = queries::language_items(db);
        let name = declaration_name(db, declaration);
        match [items.void, items.noreturn].contains(&Some(declaration)) {
            true => name.to_owned(),
            false => declaration_path(db, declaration, name),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use crate::loader::Layout;

    fn database() -> Database {
        Database::new(Layout { std: "/std".into(), project: "/project".into() }, 1)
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
