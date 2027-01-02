//! Overload and operator resolution in two passes over a whole expression, R-282. A use is a call, a method's call or
//! an operator, whose arguments are uses in turn. For the checker of a body:
//!
//! 1. `use_check` is pass one, at each use after its arguments: `fits_find` keeps the candidates that its arguments
//!    fit, in tiers, each tried only where the one before leaves none: exactly, with both operands of an operator joined
//!    into one type, and with conversions. One candidate over arguments that are known is the call at once.
//! 2. Any other use waits as an `Operand::Use` or `Argument::Use`, its fits kept, until its place is known.
//! 3. `use_decide` is pass two, at the root, once its place says what type it wants:
//!    1. `fits_pick` narrows the fits of every use from the root down to those whose result the place takes.
//!    2. `literals_default` gives untyped literals their default types where only they tell the fits left apart, and
//!       the fits are narrowed again.
//!    3. `uses_build` writes the one fit left of every use as a row, arguments first. Where several are left,
//!       `uses_end` evaluates the arguments up to one that never returns, or `undecided_report` says why they are.
//!
//! Nothing backtracks: the fits of a use are found once, and narrowing visits each a fixed number of times. A generic
//! candidate has a fit for each choice of the types it binds from arguments that wait, `BINDINGS_MAX` at most.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut, Index};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::calls::{Candidate, Receiver};
use super::candidates::{Binding, CandidateMisfit, FitAsk, Misfit};
use super::folding::Part;
use super::integers::Operand;
use super::open_values::{BranchValue, OpenGroup, OpenPart};
use super::operators::{Attached, operator_key, operator_shown};
use super::range_variables::{RangeLocal, RangeType};
use super::union_conversions::wrap_plans_find;
use super::{
    BodyChecker, Db, FunctionSignature, ImportedFile, Owner, Place, Signature, SignatureKind, Type,
    declaration_name_span, scope_name_shown,
};
use crate::database::{Declaration, Instance, SourceFile, name_text};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::NodeIndex;

// ------------------------------------------------------------------------------------------------------- scratch

/// The vectors kept for one kind of item, in `SLOTS` slots of the struct that holds them, so that no list of them grows.
/// `drawn` counts the vectors a worker's pool has taken from the reserve, and the reserve's own `is_filled` once a thread
/// asked it.
struct Pool<Item, const SLOTS: usize> {
    slots: [Vec<Item>; SLOTS],
    len: usize,
    drawn: usize,
    is_filled: bool,
}

/// The vectors of one kind a worker thread keeps at most; a vector given back above that is freed.
const LOCAL_SLOTS: usize = 24;

/// The vectors of one kind a worker thread takes from the reserve, and leaves in it as it ends, at most. A body that
/// holds more at once makes the rest anew in each thread, so that the calls of a run do not depend on the runs before.
const RESERVE_SHARE: usize = 4;

/// The vectors of one kind the reserve of all threads keeps, made at the first ask, for as many threads as
/// `RESERVE_SHARE` of each takes them.
const RESERVE_SLOTS: usize = 64;

/// The room of a vector the first time anyone asks for one, so that it grows no more in a body of ordinary size.
const POOL_FIRST_ROOM: usize = 32;

impl<Item, const SLOTS: usize> Pool<Item, SLOTS> {
    const fn new() -> Self {
        Self { slots: [const { Vec::new() }; SLOTS], len: 0, drawn: 0, is_filled: false }
    }

    fn take(&mut self) -> Option<Vec<Item>> {
        let last = self.len.checked_sub(1)?;
        self.len = last;
        Some(std::mem::take(&mut self.slots[last]))
    }

    /// Keeps `items` unless the pool is full, and then gives them back.
    fn give(&mut self, items: Vec<Item>) -> Option<Vec<Item>> {
        let Some(slot) = self.slots.get_mut(self.len) else { return Some(items) };
        *slot = items;
        self.len += 1;
        None
    }

    /// Takes a vector of the reserve. The first ask fills it with vectors of the first room, so that the calls of a run
    /// do not depend on the runs before it: they are the calls of the first, which a process pays once for each kind of
    /// item that its programs need.
    fn reserved_take(&mut self) -> Option<Vec<Item>> {
        if !self.is_filled {
            self.is_filled = true;
            while self.give(Vec::with_capacity(POOL_FIRST_ROOM)).is_none() {}
        }
        self.take()
    }

    /// Takes the last `RESERVE_SHARE` vectors of `from`, each shrunk to the first room: a grown one would make a run's
    /// calls depend on the runs before it, and what a body needs above that room it asks for again.
    fn give_share<const FROM: usize>(&mut self, from: &mut Pool<Item, FROM>) {
        for _ in 0..RESERVE_SHARE {
            let Some(mut items) = from.take() else { return };
            items.shrink_to(POOL_FIRST_ROOM);
            if self.give(items).is_some() {
                return;
            }
        }
    }
}

/// What a thread that ended left, for the next worker of any thread: a command's batches each start their workers
/// anew, and their vectors would be made again and again in place of being used again, R-378.
static RESERVE: Mutex<Pools<RESERVE_SLOTS>> = Mutex::new(Pools::new());

fn reserve_lock() -> MutexGuard<'static, Pools<RESERVE_SLOTS>> {
    RESERVE.lock().unwrap_or_else(PoisonError::into_inner)
}

// A pool is asked through `try_with`: a `Scratch` that a thread-local destructor drops after `POOLS` is gone has no pool to
// go back to and frees its vector, where `with` would panic.
thread_local! {
    static POOLS: RefCell<LocalPools> = const { RefCell::new(LocalPools(Pools::new())) };
}

/// The pools of one worker thread, whose vectors the reserve takes as the thread ends.
struct LocalPools(Pools<LOCAL_SLOTS>);

impl Drop for LocalPools {
    fn drop(&mut self) {
        reserve_lock().give_share(&mut self.0);
    }
}

/// A kind of item whose vectors a worker thread keeps between uses: the checker asks one of them for each use and gives
/// it back when the use is done, so that the allocator is called where a body holds more at once than any before it,
/// never for each use, R-378.
pub(super) trait Pooled: Sized + 'static {
    fn local_take() -> Option<Vec<Self>>;
    fn local_give(items: Vec<Self>) -> Option<Vec<Self>>;
    fn reserve_draw() -> Option<Vec<Self>>;
}

macro_rules! pooled {
    ($($item:ty => $field:ident),* $(,)?) => {
        /// All the pools of one holder, one for each kind of item, R-378.
        struct Pools<const SLOTS: usize> {
            $($field: Pool<$item, SLOTS>,)*
        }

        impl<const SLOTS: usize> Pools<SLOTS> {
            const fn new() -> Self {
                Self { $($field: Pool::new(),)* }
            }

            fn give_share<const FROM: usize>(&mut self, from: &mut Pools<FROM>) {
                $(self.$field.give_share(&mut from.$field);)*
            }
        }

        $(impl Pooled for $item {
            fn local_take() -> Option<Vec<Self>> {
                POOLS.try_with(|pools| pools.borrow_mut().0.$field.take()).ok().flatten()
            }

            fn local_give(items: Vec<Self>) -> Option<Vec<Self>> {
                POOLS.try_with(|pools| pools.borrow_mut().0.$field.give(items)).unwrap_or(None)
            }

            fn reserve_draw() -> Option<Vec<Self>> {
                POOLS
                    .try_with(|pools| {
                        let pool = &mut pools.borrow_mut().0.$field;
                        if pool.drawn >= RESERVE_SHARE {
                            return None;
                        }
                        let items = reserve_lock().$field.reserved_take()?;
                        pool.drawn += 1;
                        Some(items)
                    })
                    .ok()
                    .flatten()
            }
        })*
    };
}

pooled! {
    Candidate => candidates,
    Argument => arguments,
    FoldRef => nodes,
    Type => types,
    Option<Type> => bounds,
    Fit => fits,
    Owner => owners,
    Binding => bindings,
    Attached => attached,
    SourceFile => files,
    ImportedFile => imported_files,
    u32 => indices,
    Scratch<u32> => index_lists,
    ChoiceAbove => choices,
    Option<Operand> => operands,
    OpenAnswer => open_answers,
    OpenPart => open_parts,
    OpenGroup => open_groups,
    BranchValue => branch_values,
    Option<RangeType> => range_types,
    RangeLocal => range_locals,
    NodeIndex => members,
    Part => folded_parts,
}

/// A vector on loan from its worker's pool, empty when taken and given back when dropped.
pub(super) struct Scratch<Item>
where
    Item: Pooled,
{
    items: Vec<Item>,
}

impl<Item> Scratch<Item>
where
    Item: Pooled,
{
    pub(super) fn new() -> Self {
        let room = || Vec::with_capacity(POOL_FIRST_ROOM);
        Self { items: Item::local_take().or_else(Item::reserve_draw).unwrap_or_else(room) }
    }

    /// One that asks no pool before `started` does, for a list that few bodies need.
    pub(super) const fn unused() -> Self {
        Self { items: Vec::new() }
    }

    /// The list itself; what stays behind is `unused`, where `mem::take` would draw a vector for it.
    fn taken(&mut self) -> Self {
        std::mem::replace(self, Self::unused())
    }

    /// The vector to add to, on loan from now on where it was `unused`.
    pub(super) fn started(&mut self) -> &mut Vec<Item> {
        if self.items.capacity() == 0 {
            *self = Self::new();
        }
        &mut self.items
    }
}

impl<Item> Default for Scratch<Item>
where
    Item: Pooled,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<Item> Deref for Scratch<Item>
where
    Item: Pooled,
{
    type Target = Vec<Item>;
    fn deref(&self) -> &Vec<Item> {
        &self.items
    }
}

impl<Item> DerefMut for Scratch<Item>
where
    Item: Pooled,
{
    fn deref_mut(&mut self) -> &mut Vec<Item> {
        &mut self.items
    }
}

impl<Item> Drop for Scratch<Item>
where
    Item: Pooled,
{
    fn drop(&mut self) {
        let mut items = std::mem::take(&mut self.items);
        items.clear();
        if items.capacity() > 0 {
            Item::local_give(items);
        }
    }
}

impl<Item> FromIterator<Item> for Scratch<Item>
where
    Item: Pooled,
{
    fn from_iter<Items>(items: Items) -> Self
    where
        Items: IntoIterator<Item = Item>,
    {
        let mut scratch = Self::new();
        scratch.extend(items);
        scratch
    }
}

impl<'scratch, Item> IntoIterator for &'scratch Scratch<Item>
where
    Item: Pooled,
{
    type Item = &'scratch Item;
    type IntoIter = std::slice::Iter<'scratch, Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

impl<Item> PartialEq for Scratch<Item>
where
    Item: Pooled + PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl<Item> Clone for Scratch<Item>
where
    Item: Pooled + Clone,
{
    fn clone(&self) -> Self {
        let mut copy = Self::new();
        copy.extend_from_slice(&self.items);
        copy
    }
}

/// The types each argument of a use may have, one after the other, `ends` where those of each end: none for an untyped
/// one, and several for a use whose fits differ in their results.
#[derive(Default)]
pub(super) struct GivenTypes {
    types: Scratch<Type>,
    ends: Scratch<u32>,
}

impl GivenTypes {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Adds the types of the next argument.
    pub(super) fn argument_add<Types>(&mut self, types: Types)
    where
        Types: IntoIterator<Item = Type>,
    {
        self.types.extend(types);
        self.ends.push(row_count(self.types.len()));
    }

    pub(super) fn len(&self) -> usize {
        self.ends.len()
    }

    /// The types of each argument.
    pub(super) fn iter(&self) -> impl Iterator<Item = &[Type]> {
        (0..self.len()).map(|position| &self[position])
    }

    /// Whether no argument has a type.
    pub(super) fn has_none(&self) -> bool {
        self.types.is_empty()
    }
}

impl Index<usize> for GivenTypes {
    type Output = [Type];
    fn index(&self, position: usize) -> &[Type] {
        let start = position.checked_sub(1).map_or(0, |before| self.ends[before]);
        &self.types[start as usize..self.ends[position] as usize]
    }
}

/// A count of rows as the `u32` that indexes them: a body has no more.
pub(super) fn row_count(len: usize) -> u32 {
    u32::try_from(len).expect("a body has fewer rows than a `u32` counts")
}

/// A length of a use's name as the `u8` it is kept in: at most `NAME_INLINE_MAX`.
fn row_count_u8(len: usize) -> u8 {
    u8::try_from(len).expect("a name kept in a use is short")
}

/// The most bytes of a use's name that it keeps in itself.
const NAME_INLINE_MAX: usize = 47;

/// The name a use's functions are found by: an operator's key, which is short, kept in the use; a form of words longer
/// than the rest is kept apart.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum UseName {
    Inline { len: u8, bytes: [u8; NAME_INLINE_MAX] },
    Long(String),
}

impl Default for UseName {
    fn default() -> Self {
        Self::Inline { len: 0, bytes: [0; NAME_INLINE_MAX] }
    }
}

impl UseName {
    /// The key of an operator's symbol, `_+_` of `+`, as `operator_key` gives it.
    pub(super) fn operator(symbol: &str) -> Self {
        let is_plain = |byte: u8| b"+-*/%&|^~<>=!?@#$.:".contains(&byte);
        if symbol.is_empty() || symbol.len() + 2 > NAME_INLINE_MAX || !symbol.bytes().all(is_plain) {
            return Self::from(operator_key(symbol).as_str());
        }
        let mut bytes = [b'_'; NAME_INLINE_MAX];
        bytes[1..=symbol.len()].copy_from_slice(symbol.as_bytes());
        Self::Inline { len: row_count_u8(symbol.len() + 2), bytes }
    }
}

impl UseName {
    /// The bytes of the name, which compare as its text does without reading it as text.
    pub(super) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Inline { len, bytes } => &bytes[..usize::from(*len)],
            Self::Long(name) => name.as_bytes(),
        }
    }
}

impl From<&str> for UseName {
    fn from(name: &str) -> Self {
        if name.len() > NAME_INLINE_MAX {
            return Self::Long(name.to_owned());
        }
        let mut bytes = [0; NAME_INLINE_MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Self::Inline { len: row_count_u8(name.len()), bytes }
    }
}

impl Deref for UseName {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Self::Inline { len, bytes } => std::str::from_utf8(&bytes[..usize::from(*len)]).expect("a name is text"),
            Self::Long(name) => name,
        }
    }
}

/// What a use writes, which decides how its arguments pass: a call `f(x)` of values, a method `x.f(y)` or an index
/// `x[y]` whose first argument is the receiver, R-185, an operator `x + y` whose operands pass as receivers do, R-192,
/// and join, R-031, a shift `x << y` whose left operand keeps its type and never joins the count, R-116, and a field of
/// a view that waits, `x[..].start`, R-278.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UseForm {
    Call,
    Method,
    Operator,
    Shift,
    Member,
}

impl UseForm {
    pub(super) fn is_operator(self) -> bool {
        matches!(self, Self::Operator | Self::Shift)
    }

    /// Whether the argument at `position` passes to a pointer by its address.
    pub(super) fn is_place(self, position: usize) -> bool {
        self.is_operator() || self == Self::Method && position == 0
    }
}

/// An argument of a use, before the choice: a checked value, a receiver or an operand reached and not read, what takes
/// its type from its parameter (a literal, `.name` or a function's name), a use that waits itself, an index of
/// `BodyChecker::uses`, one whose result only its place says, `Use::is_open`, or a tuple, branches or an operator of such
/// values, a group of `OpenValues`.
#[derive(Clone, Copy)]
pub(super) enum Argument {
    Value(u32),
    Place(Receiver),
    Untyped,
    Use(u32),
    Asked(u32),
    Group(u32),
}

/// Where a use stands: the node that names the function, the span its errors point at and the byte its traps do.
#[derive(Clone, Copy)]
pub(super) struct CallSite {
    pub(super) named: NodeIndex,
    pub(super) span: Span,
    pub(super) trap: u32,
}
const _: () = assert!(size_of::<CallSite>() == 20);

/// How a value stands where a parameter wants its type, R-282, the closest first. A use's is that of its farthest
/// argument. Exact is as it is, read through its pointer, R-283, by its address as a receiver, or a value of `noreturn`
/// as any type; converted is by a conversion, a `*mut T` as a `*T`, a number widened, a value wrapped; unwritable is
/// for a position whose argument could not be written, so the use is an error.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Passing {
    Exact,
    Converted,
    Unwritable(u32),
}

/// A candidate that takes a use's arguments: its own compile time arguments, and its function over them; no `candidate`
/// for an operator that the language itself has over the operands, `language_fits_add`. It `is_open` where its result
/// names a parameter that no argument of a known type, but a literal's default, binds, and `is_unsettled` where its
/// clause holds only if an argument that never returns is of another type than `noreturn`, so no call of it is built.
pub(super) struct Fit {
    pub(super) candidate: Option<usize>,
    pub(super) arguments: Vec<Type>,
    pub(super) function: FitFunction,
    pub(super) passing: Passing,
    pub(super) is_open: bool,
    pub(super) is_unsettled: bool,
}

/// The function of a fit: the candidate's own where it has no compile time arguments, else its instance's; or the
/// language's own operator.
pub(super) enum FitFunction {
    Declared(Arc<Signature>),
    Substituted(FunctionSignature),
    Prefix { operand: [Type; 1], result: Type },
    Infix { operands: [Type; 2], result: Type },
}

impl FitFunction {
    pub(super) fn parameters(&self) -> &[Type] {
        match self {
            Self::Declared(_) | Self::Substituted(_) => &self.declared().parameters,
            Self::Prefix { operand, .. } => operand,
            Self::Infix { operands, .. } => operands,
        }
    }

    pub(super) fn result(&self) -> Type {
        match self {
            Self::Declared(_) | Self::Substituted(_) => self.declared().result,
            Self::Prefix { result, .. } | Self::Infix { result, .. } => *result,
        }
    }

    /// The function of a fit that has a candidate.
    fn declared(&self) -> &FunctionSignature {
        match self {
            Self::Declared(signature) => signature.function().expect("a fit has a function"),
            Self::Substituted(function) => function,
            Self::Prefix { .. } | Self::Infix { .. } => panic!("the language's operators are no functions"),
        }
    }
}

/// A call or an operator with the functions it may mean. Its `name` is what its functions are found by, an operator's
/// as `operator_key` gives it, empty for a call; `types` are those it gives the parameters written `T: type`, R-084;
/// `writing` is whether its place demands the writing one of a reading and writing pair, R-278; and `node` is the node
/// whose value it is, where it is an argument of its own. It `is_open` where its place says what its result is, `id(3)`
/// and `none()`: its fits are then those without a place, and `answers` keeps what it was asked.
pub(super) struct Use {
    pub(super) form: UseForm,
    pub(super) name: UseName,
    pub(super) candidates: Scratch<Candidate>,
    pub(super) types: Scratch<Type>,
    pub(super) nodes: Scratch<FoldRef>,
    pub(super) arguments: Scratch<Argument>,
    pub(super) site: CallSite,
    pub(super) writing: bool,
    pub(super) node: Option<NodeIndex>,
    pub(super) fits: Scratch<Fit>,
    pub(super) is_open: bool,
    answers: Option<RefCell<Scratch<OpenAnswer>>>,
}

/// How the result of an open use passes to a parameter of the type `wanted`.
#[derive(Clone, Copy)]
struct OpenAnswer {
    wanted: Type,
    passing: Option<Passing>,
}

/// Where a use's value goes; an operand or a receiver passes by its address too.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlaceKind {
    Statement,
    Argument,
    Operand,
}

/// The type a place wants of the use that stands there.
#[derive(Clone, Copy)]
struct Wanted {
    written: Type,
    place: PlaceKind,
}

/// The fits left of one use.
struct FitsLeft {
    index: u32,
    fits: Scratch<u32>,
}
const _: () = assert!(size_of::<FitsLeft>() == 32);

/// Why a tree of uses has no one answer: the place takes none of the several types that the root gives, one parameter
/// takes what the reading and what the writing one of a pair gives, R-282, or several derivations differ at some uses.
enum Undecided {
    Unwanted { fits: Scratch<u32> },
    Pair { index: u32, reading: u32, fits: Scratch<u32> },
    Several(Vec<FitsLeft>),
}

/// Two fits of one use, one reading where the other writes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FitPair {
    index: u32,
    reading: u32,
    writing: u32,
}

/// The use an argument stands in, with which of its fits leave which of the argument's.
struct ChoicesAbove {
    above: u32,
    position: usize,
    choices: Scratch<ChoiceAbove>,
}

#[derive(Clone, Copy)]
struct ChoiceAbove {
    above: u32,
    below: u32,
}

/// Pass two over the uses below one root, by their indices ascending, so that arguments stand before their use. Its
/// `allowed` fits are those still allowed of each use of `tree`: all, or those whose literals took their defaults.
/// `converts` says whether a value of a type stands where another is wanted by a conversion.
struct FitChooser<'uses> {
    db: Db<'uses>,
    converts: &'uses dyn Fn(Type, Type) -> bool,
    uses: &'uses [Use],
    tree: &'uses [u32],
    allowed: Scratch<Scratch<u32>>,
    pairs: RefCell<BTreeMap<FitPair, bool>>,
    pairs_covered: RefCell<BTreeMap<FitPair, bool>>,
}

impl BodyChecker<'_> {
    // ------------------------------------------------------------------------------------------------------ pass one

    /// A use over checked arguments: the call where one candidate takes them, or an operand that waits for its place.
    /// `expected` is the type its place is known to want, from which a function binds what its result alone names.
    pub(super) fn use_check(&mut self, mut checked: Use, expected: Option<Type>) -> Operand {
        let mut given = self.arguments_given(&checked);
        if let Some(refused) = self.count_refused(&checked, &given) {
            return Operand::Checked(refused);
        }
        checked.fits = self.fits_wanted(&checked, &given, expected);
        // Only where nothing takes what can be read is the view that cannot be written tried, for its error.
        let writes_unwritable = |fit: &Fit| matches!(fit.passing, Passing::Unwritable(_));
        if checked.fits.iter().all(writes_unwritable) && self.has_unwritable_view(&checked) {
            given = self.arguments_typed(&checked, true);
            checked.fits = self.fits_find(&checked, &given, expected);
        }
        self.receiver_pair_pick(&mut checked, &given);
        let Some(closest) = checked.fits.iter().min_by_key(|fit| fit.passing) else {
            if self.branches_close(&mut checked) {
                return self.use_check(checked, expected);
            }
            let misfits = self.misfits_find(&checked, &given, expected);
            if expected.is_none() && misfits.iter().any(|missed| self.is_told_by_place(&checked, missed)) {
                return self.open_use_push(checked);
            }
            // An operand that never returns may be of a type that has the operator.
            if checked.form.is_operator() && checked.arguments.iter().any(|&argument| self.is_ending(argument)) {
                return self.use_end(checked);
            }
            self.none_fits_report(&checked, &given, &misfits);
            return Operand::Checked(self.error_expression());
        };
        if let Passing::Unwritable(position) = closest.passing {
            return Operand::Checked(self.unwritable_report(&checked, &given, position as usize));
        }
        if checked.fits.iter().any(|fit| fit.is_unsettled) {
            return self.use_end(checked);
        }
        if expected.is_none() && checked.fits.iter().any(|fit| fit.is_open) {
            return self.open_use_push(checked);
        }
        let has_waiting = checked.arguments.iter().any(|argument| matches!(argument, Argument::Use(_)));
        let waits = has_waiting || self.shifts_untyped(&checked);
        if checked.fits.len() == 1 && !waits {
            return Operand::Checked(self.use_build(&mut checked, 0, TreeBuilt { tree: &[], rows: &[] }));
        }
        self.uses.push(checked);
        Operand::Use(row_count(self.uses.len()) - 1)
    }

    /// Gives the branches that wait as a call does their default, the type that they meet in, where nothing takes one of
    /// the several. `false` where there are none.
    fn branches_close(&mut self, checked: &mut Use) -> bool {
        let mut has_closed = false;
        for position in 0..checked.arguments.len() {
            let part = OpenPart { node: checked.nodes[position], argument: checked.arguments[position] };
            if !self.has_waiting_branches(part.argument) || self.open_default(part).is_none() {
                continue;
            }
            let value = self.open_value(part, None);
            checked.arguments[position] = if checked.form.is_place(position) {
                Argument::Place(self.operand_receiver(value, part.node, checked.site.named))
            } else {
                Argument::Value(value)
            };
            has_closed = true;
        }
        has_closed
    }

    /// Whether an argument is branches that wait, or a use over some.
    fn has_waiting_branches(&self, argument: Argument) -> bool {
        let Argument::Use(waiting) = argument else { return self.is_waiting_branches(argument) };
        let holds_some = |&below: &u32| {
            self.uses[below as usize].arguments.iter().any(|&argument| self.is_waiting_branches(argument))
        };
        self.uses_below(waiting).iter().any(holds_some)
    }

    /// Whether an argument is branches with a call in them that may have several types.
    pub(super) fn is_waiting_branches(&self, argument: Argument) -> bool {
        matches!(argument, Argument::Group(group) if !self.branches_types(group).is_empty())
    }

    // ------------------------------------------------------------------------------------------ a use its place completes

    /// Whether a candidate misses nothing but what its place may say, a parameter that its result names.
    fn is_told_by_place(&self, checked: &Use, missed: &CandidateMisfit) -> bool {
        let Misfit::Unbound(index) = missed.misfit else { return false };
        let function = checked.candidates[missed.candidate].signature.function();
        function.is_some_and(|function| function.result.names(self.db, Type::parameter(self.db, row_count(index))))
    }

    /// Keeps a use whose place says what its result is.
    fn open_use_push(&mut self, mut checked: Use) -> Operand {
        checked.is_open = true;
        checked.answers = Some(RefCell::default());
        self.uses.push(checked);
        Operand::Use(row_count(self.uses.len()) - 1)
    }

    /// An operand or a receiver, which takes its default type, R-261, where only its place would say its type.
    pub(super) fn operand_close(&mut self, operand: Operand) -> Operand {
        let Operand::Use(waiting) = operand else { return operand };
        if !self.uses[waiting as usize].is_open {
            return operand;
        }
        Operand::Checked(self.use_decide(waiting, None))
    }

    /// How the result of an open use passes to a parameter of the type `wanted`, asked once for each type.
    pub(super) fn open_use_passes(&self, waiting: u32, wanted: Type) -> Option<Passing> {
        if wanted.is_error() {
            return Some(Passing::Exact);
        }
        let checked = &self.uses[waiting as usize];
        let answers = checked.answers.as_ref().expect("an open use keeps its answers");
        if let Some(answer) = answers.borrow().iter().find(|answer| answer.wanted == wanted) {
            return answer.passing;
        }
        let fits = self.fits_wanted(checked, &self.arguments_given(checked), Some(wanted));
        let results = fits.iter().map(|fit| fit.function.result());
        let passing = results
            .filter_map(|result| {
                let is_exact = result == wanted || result.is_never(self.db);
                let converts = || self.value_converts(result, wanted).then_some(Passing::Converted);
                if is_exact { Some(Passing::Exact) } else { converts() }
            })
            .min();
        answers.borrow_mut().push(OpenAnswer { wanted, passing });
        passing
    }

    /// The fits of a use whose place may want a type: its result binds from the type itself, else from the payload of an
    /// `@implicit` variant that the value is then wrapped in, R-120.
    fn fits_wanted(&self, checked: &Use, given: &GivenTypes, expected: Option<Type>) -> Scratch<Fit> {
        let fits = self.fits_find(checked, given, expected);
        let Some(wanted) = expected.filter(|_| fits.is_empty()) else { return fits };
        let gives = |payload: Type| {
            let gives = |fit: &Fit| fit.function.result() == payload;
            payload != wanted && self.fits_find(checked, given, Some(payload)).iter().any(gives)
        };
        match &wrap_plans_find(self.db, wanted, &gives)[..] {
            [plan] => self.fits_find(checked, given, Some(plan.built_type)),
            _ => fits,
        }
    }

    /// Finds the fits of an open use anew, now that its place is known; its error where there are none.
    fn open_use_close(&mut self, root: u32, expected: Option<Type>) -> Option<u32> {
        if expected.is_some() {
            let checked = &self.uses[root as usize];
            self.uses[root as usize].fits = self.fits_wanted(checked, &self.arguments_given(checked), expected);
        }
        if self.uses[root as usize].fits.iter().any(|fit| fit.is_unsettled) {
            return self.uses_end(root);
        }
        if !self.uses[root as usize].fits.is_empty() {
            return None;
        }
        let checked = self.uses[root as usize].taken();
        let given = self.arguments_given(&checked);
        let misfits = self.misfits_find(&checked, &given, expected);
        self.none_fits_report(&checked, &given, &misfits);
        Some(self.error_expression())
    }

    // ----------------------------------------------------------------------------------------------- what is given

    pub(super) fn arguments_given(&self, checked: &Use) -> GivenTypes {
        self.arguments_typed(checked, false)
    }

    /// Whether an argument that waits is an index whose writing view cannot be written.
    fn has_unwritable_view(&self, checked: &Use) -> bool {
        checked.arguments.iter().any(|argument| {
            let Argument::Use(waiting) = *argument else { return false };
            self.uses[waiting as usize].fits.iter().any(|fit| matches!(fit.passing, Passing::Unwritable(_)))
        })
    }

    /// The types of the arguments, those of a view that cannot be written among them where `with_unwritable`.
    fn arguments_typed(&self, checked: &Use, with_unwritable: bool) -> GivenTypes {
        let mut given = GivenTypes::new();
        for (position, (&argument, &node)) in checked.arguments.iter().zip(&checked.nodes).enumerate() {
            if position == 1
                && self.counts_untyped(checked)
                && let [shifted] = given[0]
            {
                given.argument_add(self.scalar_read(shifted).filter(|&shifted| is_integer(shifted)));
                continue;
            }
            match argument {
                Argument::Value(value) => given.argument_add([self.type_of(value)]),
                Argument::Place(receiver) => given.argument_add([self.receiver_type(receiver)]),
                Argument::Untyped => given.argument_add(self.known_function_type(node)),
                Argument::Asked(_) => given.argument_add([]),
                Argument::Group(group) => given.argument_add(self.branches_types(group).iter().copied()),
                Argument::Use(index) => {
                    given.argument_add(self.uses[index as usize].results_of(with_unwritable).iter().copied());
                }
            }
        }
        given
    }

    /// Whether a use shifts by an untyped number, which takes the type of the integer it shifts, R-116.
    fn counts_untyped(&self, checked: &Use) -> bool {
        checked.form == UseForm::Shift && self.is_untyped_number(checked, 1)
    }

    /// Whether a use shifts an untyped number, whose type its place gives, R-116.
    fn shifts_untyped(&self, checked: &Use) -> bool {
        checked.form == UseForm::Shift && self.is_untyped_number(checked, 0)
    }

    fn is_untyped_number(&self, checked: &Use, position: usize) -> bool {
        let default = || self.literal_default(checked.nodes[position]);
        matches!(checked.arguments[position], Argument::Untyped) && default().is_some_and(is_integer)
    }

    /// The type that the argument at `position` takes of the integer that a function shifts, `None` where it is no
    /// untyped count of one. A shifted value never widens, so its parameter's type is its own.
    pub(super) fn count_type(&self, checked: &Use, position: usize, parameters: &[Type]) -> Option<Type> {
        let shifted = parameters.first().filter(|_| position == 1 && self.counts_untyped(checked))?;
        self.scalar_read(*shifted).filter(|&shifted| is_integer(shifted))
    }

    /// The error of a count that the type of the integer it shifts does not hold.
    fn count_refused(&mut self, checked: &Use, given: &GivenTypes) -> Option<u32> {
        if !self.counts_untyped(checked) {
            return None;
        }
        let shifted = given[1].first()?.as_scalar()?;
        let count = checked.nodes[1];
        if self.number_fits(count, shifted) {
            return None;
        }
        self.fold_check(count, Some(Type::scalar(shifted)));
        Some(self.error_expression())
    }

    /// The candidates the arguments fit, those of the first tier that leaves any.
    pub(super) fn fits_find(&self, checked: &Use, given: &GivenTypes, expected: Option<Type>) -> Scratch<Fit> {
        let mut fits: Scratch<Fit> = Scratch::new();
        let ask = FitAsk { checked, given, expected, index: 0 };
        for index in 0..checked.candidates.len() {
            let _ = self.candidate_fits(&FitAsk { index, ..ask }, &mut fits);
        }
        self.language_fits_add(checked, given, &mut fits);
        // A place that demands the writing one of a pair takes no reading one, whether or not its receiver is written.
        let writes = |fit: &Fit| {
            let first = fit.function.parameters().first().and_then(|first| first.pointee(self.db));
            first.is_some_and(|(_, mutable)| mutable)
        };
        if checked.writing && fits.iter().any(writes) {
            fits.retain(writes);
        }
        // Of the places an index names the reading ones are taken, which `receiver_again` reaches to be written, R-278.
        let is_reading_index = !checked.writing && checked.is_index(self.db);
        if is_reading_index {
            self.paired_writing_judge(checked, &mut fits);
        }
        let reads = |fit: &Fit| !writes(fit) || !fit.function.result().is_pointer(self.db);
        let is_exact = |fit: &Fit| fit.passing == Passing::Exact;
        // The writing view of what cannot be written stays, since a place that takes it alone has its error.
        let is_kept = |fit: &Fit| is_exact(fit) || is_reading_index && matches!(fit.passing, Passing::Unwritable(_));
        if fits.iter().any(is_exact) {
            fits.retain(is_kept);
            if is_reading_index && fits.iter().any(reads) {
                fits.retain(reads);
            }
            return fits;
        }
        if is_reading_index && fits.iter().any(reads) {
            fits.retain(reads);
        }
        if let Some(joined) = self.operands_join(checked.form, given) {
            let mut joined_fits: Scratch<Fit> = Scratch::new();
            let ask = FitAsk { given: &joined, ..ask };
            for index in 0..checked.candidates.len() {
                let _ = self.candidate_fits(&FitAsk { index, ..ask }, &mut joined_fits);
            }
            joined_fits.retain(|fit| self.takes_joined(fit, given, &joined));
            if joined_fits.iter().any(is_exact) {
                joined_fits.retain(is_exact);
                return joined_fits;
            }
            // A candidate that takes the operands as they are is not counted a second time for the joined ones.
            joined_fits.retain(|joined| {
                !fits.iter().any(|fit| fit.candidate == joined.candidate && fit.passing <= joined.passing)
            });
            fits.extend(joined_fits.drain(..));
        }
        // An operator that only a literal's class brings fits exactly or not at all, R-192.
        fits.retain(|fit| !fit.candidate.is_some_and(|index| self.is_brought_by_literal(checked, index, given)));
        let is_converted = |fit: &Fit| fit.passing == Passing::Converted;
        if fits.iter().any(is_converted) {
            fits.retain(is_converted);
        }
        fits
    }

    /// Drops each fit of an index that writes through a pointer where another fit reads what it writes, differs in
    /// nothing else and names the same place. Of two views the reading one fits as exactly as the writing one.
    fn paired_writing_judge(&self, checked: &Use, fits: &mut Scratch<Fit>) {
        let mut index = 0;
        while index < fits.len() {
            let writing = &fits[index];
            let reads = |reading: &Fit| checked.reads_what_writes(self.db, reading, writing);
            let Some(reading) = fits.iter().position(reads) else {
                index += 1;
                continue;
            };
            let [result, read] = [writing, &fits[reading]].map(|fit| fit.function.result());
            if result.is_pointer(self.db) || result == read {
                fits.remove(index);
                continue;
            }
            fits[reading].passing = fits[reading].passing.min(writing.passing);
            index += 1;
        }
    }

    /// Why each candidate that the arguments do not fit does not.
    pub(super) fn misfits_find(
        &self,
        checked: &Use,
        given: &GivenTypes,
        expected: Option<Type>,
    ) -> Vec<CandidateMisfit> {
        let mut misfits = Vec::new();
        let ask = FitAsk { checked, given, expected, index: 0 };
        for index in 0..checked.candidates.len() {
            if let Err(misfit) = self.candidate_fits(&FitAsk { index, ..ask }, &mut Vec::new()) {
                misfits.push(CandidateMisfit { candidate: index, misfit });
            }
        }
        misfits
    }

    /// Whether a fit takes two joined operands as they are but for a pointer that narrows, since joining widened them
    /// already, and writes through none that it widened, which stands in a temporary and is no `mut` place, R-185.
    fn takes_joined(&self, fit: &Fit, given: &GivenTypes, joined: &GivenTypes) -> bool {
        let pointee = |written: Type| written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        fit.function.parameters().iter().enumerate().all(|(position, &parameter)| {
            let is_written = parameter.pointee(self.db).is_some_and(|(_, mutable)| mutable);
            let is_widened = joined[position] != given[position];
            pointee(joined[position][0]) == pointee(parameter) && !(is_written && is_widened)
        })
    }

    /// The types of two operands joined into the one that the other widens to, R-031, or into the reading pointer of a
    /// `*mut T` beside a `*T`, R-283; `None` where either has no one type or neither widens.
    fn operands_join(&self, form: UseForm, given: &GivenTypes) -> Option<GivenTypes> {
        if form != UseForm::Operator || given.len() != 2 {
            return None;
        }
        let (&[left], &[right]) = (&given[0], &given[1]) else { return None };
        let joined = |left: Type, right: Type| {
            let mut joined = GivenTypes::new();
            joined.argument_add([left]);
            joined.argument_add([right]);
            joined
        };
        if left.narrows_to(self.db, right) || right.narrows_to(self.db, left) {
            let reading = if left.narrows_to(self.db, right) { right } else { left };
            return Some(joined(reading, reading));
        }
        let [left_read, right_read] = [left, right].map(|written| self.scalar_read(written).unwrap_or(written));
        if left_read.widens_to(right_read) {
            return Some(joined(right_read, right));
        }
        right_read.widens_to(left_read).then(|| joined(left, left_read))
    }

    /// The scalar a value is or points to.
    pub(super) fn scalar_read(&self, written: Type) -> Option<Type> {
        let read = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        read.as_scalar().map(|_| read)
    }

    /// Whether the operand at `position` may widen into a parameter of a function: never the value a shift moves, R-116,
    /// and never either of two scalars that join in neither direction, R-192.
    pub(super) fn operand_widens(&self, ask: WidenAsk<'_>) -> bool {
        let WidenAsk { form, given, parameters, position } = ask;
        if form == UseForm::Shift {
            return position > 0;
        }
        if form != UseForm::Operator || given.len() != 2 {
            return true;
        }
        let other = match &given[1 - position] {
            [] => return true,
            [only] => *only,
            // One that may have several types fits exactly, so it has its parameter's.
            _ => parameters[1 - position],
        };
        let Some(other) = self.scalar_read(other) else { return true };
        given[position]
            .iter()
            .filter_map(|&written| self.scalar_read(written))
            .all(|own| own == other || own.widens_to(other) || other.widens_to(own))
    }

    /// Whether an operator is attached to a scalar that no operand has, so that only a literal's class brought it
    /// beside an operand of a known type.
    pub(super) fn is_brought_by_literal(&self, checked: &Use, candidate: usize, given: &GivenTypes) -> bool {
        if !checked.form.is_operator() || given.has_none() {
            return false;
        }
        let Some(Owner::Scalar(owner)) = checked.candidates[candidate].owner(self.db) else { return false };
        let owner = Type::scalar(owner);
        !given.iter().flatten().any(|&written| self.scalar_read(written) == Some(owner))
    }

    /// Of functions of one name that differ in their receiver's pointer, whose results are no reading and writing pair,
    /// the one that the receiver's place picks, R-194: `walk` over a `mut` array gives `*mut` entries.
    /// A view that may be read or written picks none: it reads where nothing else writes, R-278.
    fn receiver_pair_pick(&self, checked: &mut Use, given: &GivenTypes) {
        if checked.form != UseForm::Method
            || checked.fits.len() < 2
            || given[0].len() > 1 && self.is_of_one_type(checked.arguments[0], &given[0])
        {
            return;
        }
        let picks = |reading: &Fit, writing: &Fit| {
            let [read, written] = [reading, writing].map(|fit| &fit.function);
            let (Some((&read_first, read_rest)), Some((&written_first, written_rest))) =
                (read.parameters().split_first(), written.parameters().split_first())
            else {
                return false;
            };
            written_first.narrows_to(self.db, read_first)
                && read_rest == written_rest
                && !is_read_as(self.db, read.result(), written.result())
                && !is_read_as(self.db, written.result(), read.result())
        };
        let is_dropped: Scratch<u32> = checked
            .fits
            .iter()
            .map(|reading| u32::from(checked.fits.iter().any(|writing| picks(reading, writing))))
            .collect();
        let mut dropped = is_dropped.iter();
        checked.fits.retain(|_| dropped.next() != Some(&1));
    }

    // ------------------------------------------------------------------------------------------------------ pass two

    /// The value of a use that waits, once its place is known, `expected` the type the place wants.
    pub(super) fn use_decide(&mut self, root: u32, expected: Option<Type>) -> u32 {
        // What stands in a place in error has that error, R-380.
        if expected.is_some_and(Type::is_error) {
            return self.error_expression();
        }
        let is_mistaken = self.is_argument_mistaken(Argument::Use(root));
        if !is_mistaken && expected.is_none() && self.shifts_untyped(&self.uses[root as usize]) {
            return self.uses_end(root).unwrap_or_else(|| self.shift_untyped_report(root));
        }
        if self.uses[root as usize].is_open
            && let Some(refused) = self.open_use_close(root, expected)
        {
            return refused;
        }
        let tree = self.uses_below(root);
        let wanted = expected.map(|written| Wanted { written, place: PlaceKind::Statement });
        match self.fits_choose(&tree, wanted) {
            Ok(chosen) => {
                if let Some(refused) = self.unwritable_chosen(&tree, &chosen) {
                    return refused;
                }
                let value = self.uses_build(&tree, &chosen);
                if is_mistaken {
                    self.calls_mistaken.insert(value);
                }
                value
            }
            // The error below it is the only one, R-282.
            Err(_) if is_mistaken => self.error_expression(),
            Err(undecided) => {
                let mistake = self.root_unwanted(root, expected).unwrap_or(undecided);
                let is_unwanted = matches!(mistake, Undecided::Unwanted { .. });
                let ended = if is_unwanted { None } else { self.uses_end(root) };
                ended.unwrap_or_else(|| self.undecided_report(root, expected, &mistake))
            }
        }
    }

    /// The value of a use of which an argument never returns, without a choice.
    fn use_end(&mut self, checked: Use) -> Operand {
        self.uses.push(checked);
        let ended = self.uses_end(row_count(self.uses.len()) - 1);
        Operand::Checked(ended.expect("an argument never returns"))
    }

    /// The value of a tree of uses in which an argument never returns, R-060, and which so needs no choice: what stands
    /// before that argument, then the argument. `None` where there is none such.
    fn uses_end(&mut self, root: u32) -> Option<u32> {
        let mut ending: Scratch<u32> = Scratch::new();
        let mut rows: Scratch<u32> = Scratch::new();
        for &index in self.uses_below(root).iter() {
            let ended_row = |argument: Argument| {
                let Argument::Use(below) = argument else { return None };
                ending.binary_search(&below).ok().map(|position| rows[position])
            };
            let arguments = &self.uses[index as usize].arguments;
            if !arguments.iter().any(|&argument| self.is_ending(argument) || ended_row(argument).is_some()) {
                continue;
            }
            let checked = self.uses[index as usize].taken();
            let mut values: Scratch<u32> = Scratch::new();
            for (&argument, &node) in checked.arguments.iter().zip(&checked.nodes) {
                values.push(if let Some(row) = ended_row(argument) {
                    row
                } else if let Argument::Place(receiver) = argument {
                    self.place_value(receiver.place)
                } else {
                    self.open_value(OpenPart { node, argument }, None)
                });
            }
            let value = self.ended_value(&values);
            self.use_seen(&checked, value);
            ending.push(index);
            rows.push(value);
        }
        rows.last().copied()
    }

    /// Whether an argument never returns.
    pub(super) fn is_ending(&self, argument: Argument) -> bool {
        if let Argument::Place(receiver) = argument {
            return self.receiver_type(receiver).is_never(self.db);
        }
        self.argument_value(argument).is_some_and(|value| self.type_of(value).is_never(self.db))
    }

    /// The error of a chosen fit that writes what cannot be written, the first of a tree.
    fn unwritable_chosen(&mut self, tree: &[u32], chosen: &[u32]) -> Option<u32> {
        let (index, position) = tree.iter().zip(chosen).find_map(|(&index, &fit)| {
            let Passing::Unwritable(position) = self.uses[index as usize].fits[fit as usize].passing else {
                return None;
            };
            Some((index as usize, position as usize))
        })?;
        let checked = self.uses[index].taken();
        let given = self.arguments_given(&checked);
        Some(self.unwritable_report(&checked, &given, position))
    }

    /// The one type a root gives where its place takes neither it nor a conversion of it, which no choice below mends. Of
    /// a view that reads and one that writes the error names the reading one.
    fn root_unwanted(&self, root: u32, expected: Option<Type>) -> Option<Undecided> {
        let checked = &self.uses[root as usize];
        let (given, expected) = (checked.results(), expected?);
        let passes = |&given: &Type| given.is_never(self.db) || self.value_converts(given, expected);
        if !checked.is_of_one_type(self.db, &given) || given.iter().any(passes) {
            return None;
        }
        let is_named = |&fit: &u32| {
            let result = checked.fits[fit as usize].function.result();
            !given.iter().any(|&reading| result.narrows_to(self.db, reading))
        };
        Some(Undecided::Unwanted { fits: (0..row_count(checked.fits.len())).filter(is_named).collect() })
    }

    /// Whether a value of a type stands where another is wanted, by a conversion too.
    fn value_converts(&self, given: Type, wanted: Type) -> bool {
        self.value_bind(wanted, given, &mut Vec::new()).is_some()
    }

    /// Whether the types that an argument may have convert as one does, `Use::is_of_one_type`.
    pub(super) fn is_of_one_type(&self, argument: Argument, types: &[Type]) -> bool {
        let converts_as_one = |held: Argument| matches!(held, Argument::Use(waiting) if self.uses[waiting as usize].is_of_one_type(self.db, types));
        types.len() == 1 || self.holds(argument, &converts_as_one)
    }

    /// The type of a use that gives several where nothing says one, R-261, R-278; `None` where the defaults leave
    /// several.
    pub(super) fn use_default(&self, waiting: u32) -> Option<Type> {
        let checked = &self.uses[waiting as usize];
        if checked.fits.is_empty() || self.shifts_untyped(checked) {
            return None;
        }
        let chosen = self.fits_choose(&self.uses_below(waiting), None).ok()?;
        Some(checked.fits[*chosen.last()? as usize].function.result())
    }

    /// The uses of a tree, ascending: an argument was added before the use it stands in.
    fn uses_below(&self, root: u32) -> Scratch<u32> {
        let mut tree: Scratch<u32> = Scratch::new();
        tree.push(root);
        let mut next = 0;
        while let Some(&index) = tree.get(next) {
            let arguments = &self.uses[index as usize].arguments;
            let used = |&argument: &Argument| if let Argument::Use(below) = argument { Some(below) } else { None };
            tree.extend(arguments.iter().filter_map(used));
            next += 1;
        }
        tree.sort_unstable();
        tree
    }

    /// The one fit left of each use of a tree.
    fn fits_choose(&self, tree: &[u32], wanted: Option<Wanted>) -> Result<Scratch<u32>, Undecided> {
        let converts = |given: Type, wanted: Type| self.value_converts(given, wanted);
        let all_fits = |&index: &u32| (0..row_count(self.uses[index as usize].fits.len())).collect();
        let mut chooser = FitChooser {
            db: self.db,
            converts: &converts,
            uses: &self.uses,
            tree,
            allowed: tree.iter().map(all_fits).collect(),
            pairs: RefCell::default(),
            pairs_covered: RefCell::default(),
        };
        let mut left = match chooser.fits_pick(wanted) {
            Ok(left) => left,
            Err(undecided) => {
                let all: Scratch<Scratch<u32>> = tree.iter().map(all_fits).collect();
                if !self.branches_default(&mut chooser, &all) {
                    return Err(undecided);
                }
                chooser.fits_pick(wanted)?
            }
        };
        if self.views_read(&mut chooser, &left)
            && let Ok(read) = chooser.fits_pick(wanted)
        {
            left = read;
        }
        // Literals tell first, then the type that branches meet in, then the literals that this left.
        for tells in [Self::literals_default, Self::branches_default, Self::literals_default] {
            if left.iter().any(|fits| fits.len() > 1)
                && tells(self, &mut chooser, &left)
                && let Ok(told) = chooser.fits_pick(wanted)
            {
                left = told;
            }
        }
        if left.iter().all(|fits| fits.len() == 1) {
            return Ok(left.into_iter().map(|fits| fits[0]).collect());
        }
        Err(chooser.undecided_find(left))
    }

    /// Allows only the reading view of each index whose place takes either, since "anything else reads", R-278. `false`
    /// where there is none such.
    fn views_read(&self, chooser: &mut FitChooser<'_>, left: &[Scratch<u32>]) -> bool {
        let is_open = |(position, fits): (usize, &Scratch<u32>)| {
            fits.len() > 1 && self.uses[chooser.tree[position] as usize].is_index(self.db)
        };
        if !left.iter().enumerate().any(is_open) {
            return false;
        }
        let mut allowed: Scratch<Scratch<u32>> = left.iter().cloned().collect();
        for (position, fits) in left.iter().enumerate().filter(|&(position, fits)| is_open((position, fits))) {
            let checked = &self.uses[chooser.tree[position] as usize];
            let fit = |index: u32| &checked.fits[index as usize];
            allowed[position].retain(|&writing| {
                let is_read = |&reading: &u32| checked.reads_what_writes(self.db, fit(reading), fit(writing));
                !fits.iter().any(is_read)
            });
        }
        chooser.allow(allowed)
    }

    /// Allows only the fits in which every literal that tells the fits left apart takes its default type, R-261, all
    /// over the expression at once. `false` where a value of a known type tells some apart, where no literal does, and
    /// where no derivation is left.
    fn literals_default(&self, chooser: &mut FitChooser<'_>, left: &[Scratch<u32>]) -> bool {
        let mut allowed: Scratch<Scratch<u32>> = left.iter().cloned().collect();
        let mut has_default = false;
        for (position, fits) in left.iter().enumerate().filter(|(_, fits)| fits.len() > 1) {
            let index = chooser.tree[position];
            let checked = &self.uses[index as usize];
            let parameter = |fit: u32, argument: usize| checked.fits[fit as usize].function.parameters()[argument];
            for (place, (&argument, &node)) in checked.arguments.iter().zip(&checked.nodes).enumerate() {
                if fits.iter().all(|&fit| parameter(fit, place) == parameter(fits[0], place)) {
                    continue;
                }
                match argument {
                    Argument::Value(_) | Argument::Place(_) => return false,
                    Argument::Use(below) if chooser.gives_several(below, left) => {}
                    Argument::Use(_) => return false,
                    Argument::Group(_) if self.is_waiting_branches(argument) => return false,
                    Argument::Untyped | Argument::Asked(_) | Argument::Group(_) => {
                        let Some(default) = self.open_default(OpenPart { node, argument }) else { continue };
                        has_default = true;
                        // A count takes the type of the integer it shifts, R-116.
                        let follows_shifted = |fit: u32| {
                            checked.form == UseForm::Shift
                                && place == 1
                                && self.scalar_read(parameter(fit, 0)).is_some_and(is_integer)
                        };
                        allowed[position].retain(|&fit| {
                            let written = parameter(fit, place);
                            self.pointee_or_self(written) == self.pointee_or_self(default) || follows_shifted(fit)
                        });
                    }
                }
            }
        }
        has_default && chooser.allow(allowed)
    }

    /// Allows only the fits that take branches with a waiting call as a value of the type that they meet in passes, the
    /// closest way: branches have a type of their own where nothing says one. `false` where there are none.
    fn branches_default(&self, chooser: &mut FitChooser<'_>, left: &[Scratch<u32>]) -> bool {
        let mut allowed: Scratch<Scratch<u32>> = left.iter().cloned().collect();
        let mut has_default = false;
        for (fits, &index) in allowed.iter_mut().zip(chooser.tree) {
            let checked = &self.uses[index as usize];
            for (place, (&argument, &node)) in checked.arguments.iter().zip(&checked.nodes).enumerate() {
                if !self.is_waiting_branches(argument) {
                    continue;
                }
                let Some(default) = self.open_default(OpenPart { node, argument }) else { continue };
                has_default = true;
                let passes = |&fit: &u32| {
                    let written = checked.fits[fit as usize].function.parameters()[place];
                    let is_read = self.pointee_or_self(written) == self.pointee_or_self(default);
                    let converts = || self.value_bind(written, default, &mut Vec::new());
                    if is_read { Some(Passing::Exact) } else { converts() }
                };
                let closest = fits.iter().filter_map(passes).min();
                fits.retain(|fit| closest.is_some() && passes(fit) == closest);
            }
        }
        has_default && chooser.allow(allowed)
    }

    // ------------------------------------------------------------------------------------------------- the call's rows

    /// The rows of every use of a tree, arguments first, by the fit chosen of each; the value of the root.
    fn uses_build(&mut self, tree: &[u32], chosen: &[u32]) -> u32 {
        let mut built: Scratch<u32> = Scratch::new();
        for (&index, &fit) in tree.iter().zip(chosen) {
            let fits = self.uses[index as usize].fits.taken();
            let mut checked = Use { fits, ..self.uses[index as usize].taken() };
            let row = self.use_build(&mut checked, fit as usize, TreeBuilt { tree, rows: &built });
            built.push(row);
        }
        *built.last().expect("a tree holds its root")
    }

    /// The call of one fit: each argument as its parameter takes it, a use among them by the row `built` for it.
    fn use_build(&mut self, checked: &mut Use, fit: usize, rows: TreeBuilt<'_>) -> u32 {
        // The fit is built once, so its compile time arguments go to the instance as they are.
        let arguments = std::mem::take(&mut checked.fits[fit].arguments);
        let Fit { candidate, function, .. } = &checked.fits[fit];
        let Some(candidate) = candidate.map(|index| &checked.candidates[index]) else {
            return self.language_operator_build(checked, function, rows);
        };
        let function = function.declared();
        let mut passed: Scratch<u32> = Scratch::new();
        for (position, &argument) in checked.arguments.iter().enumerate() {
            let (node, parameter) = (checked.nodes[position], function.parameters[position]);
            let is_place = checked.form.is_place(position);
            passed.push(match argument {
                Argument::Value(value) => {
                    let declaration = candidate.declaration;
                    self.argument_coerce(Coerced { value, node, parameter, declaration, position });
                    value
                }
                Argument::Place(receiver) => self.receiver_value(receiver, parameter),
                Argument::Use(below) => {
                    let value = rows.row_of(below);
                    if is_place {
                        self.use_place_value(value, node, parameter)
                    } else {
                        let declaration = candidate.declaration;
                        self.argument_coerce(Coerced { value, node, parameter, declaration, position });
                        value
                    }
                }
                Argument::Asked(_) | Argument::Group(_) => {
                    let wanted = if is_place { self.pointee_or_self(parameter) } else { parameter };
                    let part = OpenPart { node, argument };
                    let is_default = is_default_bound(self.db, checked, &candidate.signature, position)
                        && self.open_default(part) == Some(wanted);
                    let around = std::mem::replace(&mut self.ranges.is_default, is_default);
                    let value = self.open_value_build(part, Some(wanted));
                    self.ranges.is_default = around;
                    if is_place {
                        passed.push(self.use_place_value(value, node, parameter));
                        continue;
                    }
                    let declaration = candidate.declaration;
                    self.argument_coerce(Coerced { value, node, parameter, declaration, position });
                    value
                }
                Argument::Untyped => match self.count_type(checked, position, &function.parameters) {
                    Some(shifted) => {
                        let count = self.fold_check(node, Some(shifted));
                        self.use_place_value(count, node, parameter)
                    }
                    None => self.untyped_argument_value(node, parameter, is_place),
                },
            });
        }
        if candidate.declaration == self.holder.declaration(self.db) {
            self.own_shape_report(checked, candidate);
        }
        self.seen_at(checked.site.named).uses(checked.site.span, Target::Declaration(candidate.declaration));
        let instance = Instance::new(self.db, candidate.declaration, arguments);
        let called = self.call_push(instance, function, &passed, checked.site.trap);
        self.use_seen(checked, called);
        self.path_ended |= self.type_of(called).is_never(self.db);
        called
    }

    /// Records the type of the value of a use, for the editor.
    fn use_seen(&mut self, checked: &Use, value: u32) {
        if let Some(node) = checked.node {
            self.seen_at(node).typed(|| self.view.span(node), self.type_of(value));
        }
    }

    /// The operator that the language itself has over operands of the types that `function` takes.
    fn language_operator_build(&mut self, checked: &Use, function: &FitFunction, below: TreeBuilt<'_>) -> u32 {
        if checked.form == UseForm::Member
            && let [Argument::Use(waiting)] = checked.arguments[..]
        {
            let start = self.expression_count();
            let place = self.place_of(below.row_of(waiting));
            let path = self.members_from_index(checked.site.named).unwrap_or_default();
            return self.members_value(&path[1..], place, start);
        }
        let mut operands: Scratch<u32> = Scratch::new();
        for (position, &argument) in checked.arguments.iter().enumerate() {
            let node = checked.nodes[position];
            operands.push(if let Argument::Use(waiting) = argument {
                below.row_of(waiting)
            } else if let Argument::Place(receiver) = argument {
                receiver.reached[0]
            } else {
                self.open_value(OpenPart { node, argument }, Some(function.parameters()[position]))
            });
        }
        let (symbol, operator) = (checked.name.trim_matches('_'), checked.site.named);
        let value = if let [left, right] = operands[..] {
            self.binary_values_check(left, right, symbol, operator)
        } else {
            self.prefix_operator_check(operands[0], symbol, operator)
        };
        self.use_seen(checked, value);
        value
    }

    /// A checked argument into its parameter's type, a mismatch naming the parameter.
    fn argument_coerce(&mut self, coerced: Coerced) {
        let Coerced { value, node, parameter, declaration, position } = coerced;
        let reported = self.body.diagnostics.len();
        self.coerce_at(value, self.fold_span(node), parameter);
        if self.body.diagnostics.len() > reported {
            self.parameter_label(reported, declaration, position);
        }
    }

    /// The value of a use as an operand or a receiver, by the address of a temporary where the parameter is a pointer.
    fn use_place_value(&mut self, value: u32, node: FoldRef, parameter: Type) -> u32 {
        let given = self.type_of(value);
        let read = given.pointee(self.db).map_or(given, |(pointee, _)| pointee);
        // Joined into the wider type of the operand beside it, R-031, whose address is that of a temporary.
        if parameter.pointee(self.db).is_some_and(|(wanted, _)| read != wanted && read.widens_to(wanted)) {
            let place = self.place_of(value);
            let place = self.place_through(place);
            let widened = self.place_value(place);
            return self.temporary_address(widened, node, parameter);
        }
        if parameter.is_pointer(self.db) && !given.is_pointer(self.db) && !given.is_never(self.db) {
            return self.temporary_address(value, node, parameter);
        }
        self.coerce_at(value, self.fold_span(node), parameter);
        value
    }

    /// An untyped argument as its parameter takes it.
    fn untyped_argument_value(&mut self, node: FoldRef, parameter: Type, is_place: bool) -> u32 {
        if parameter.as_known_function(self.db).is_some() {
            return self.known_function_pass(node, parameter);
        }
        match parameter.pointee(self.db) {
            Some((pointee, _)) if is_place && self.literal_default(node).is_some() => {
                let value = self.fold_check(node, Some(pointee));
                self.temporary_address(value, node, parameter)
            }
            _ => self.fold_check(node, Some(parameter)),
        }
    }

    /// The address of a value without storage, which a reading pointer may hold for the call, R-185.
    pub(super) fn temporary_address(&mut self, value: u32, node: FoldRef, parameter: Type) -> u32 {
        let Some((pointee, _)) = parameter.pointee(self.db) else { panic!("an address is of a pointer's type") };
        self.coerce_at(value, self.fold_span(node), pointee);
        let place = self.place_push(Place::Value(value), pointee);
        self.address_push(place, false)
    }

    // ------------------------------------------------------------------------------------------------------ the errors

    /// The one error of a tree that no one derivation answers.
    fn undecided_report(&mut self, root: u32, expected: Option<Type>, undecided: &Undecided) -> u32 {
        let error = match undecided {
            Undecided::Unwanted { fits } => self.unwanted_error(root, fits, expected),
            Undecided::Pair { index, reading, fits } => self.pair_error(*index, *reading, fits),
            Undecided::Several(several) => {
                if let [FitsLeft { index, fits }] = several.as_slice()
                    && let Some(error) = self.function_name_undecided(&self.uses[*index as usize], fits)
                {
                    error
                } else {
                    self.several_error(root, several)
                }
            }
        };
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The root gives several types and its place wants another, R-282.
    fn unwanted_error(&self, root: u32, fits: &[u32], expected: Option<Type>) -> Diagnostic {
        let checked = &self.uses[root as usize];
        let mut given: Vec<String> = Vec::new();
        for &fit in fits {
            let result = format!("`{}`", self.name(checked.fits[fit as usize].function.result()));
            if !given.contains(&result) {
                given.push(result);
            }
        }
        let wanted = expected.map(|expected| self.name(expected)).unwrap_or_default();
        let found = if given.len() == 1 { given.remove(0) } else { format!("one of {}", given.join(", ")) };
        let message = format!("expected `{wanted}`, found {found}");
        let error = Diagnostic::error(Code::TypeMismatch, message).with_primary(checked.site.span, "not of the type");
        self.fits_named(error, checked, fits)
    }

    /// A parameter takes what both the reading and the writing one of a pair give, R-282: the fix names the type.
    fn pair_error(&self, index: u32, reading: u32, fits: &[u32]) -> Diagnostic {
        let checked = &self.uses[index as usize];
        let result = self.name(checked.fits[reading as usize].function.result());
        let span = checked.node.map_or(checked.site.span, |node| self.view.span(node));
        let message = "a reading and a writing overload both fit the parameter this argument is passed to";
        let written = checked.node.map_or("...", |node| self.view.text(node));
        let error = Diagnostic::error(Code::OverloadAmbiguous, message.to_owned())
            .with_primary(span, "either may be meant")
            .with_help(format!("give it a type first, `let view: {result} = {written};`, and pass `view`"))
            .with_edit(Applicability::Suggested, span, "view");
        self.fits_named(error, checked, fits)
    }

    /// Several derivations: the error stands at the root, each use where they differ beside it, R-282.
    fn several_error(&self, root: u32, several: &[FitsLeft]) -> Diagnostic {
        let at_root = &self.uses[root as usize];
        let count = several.iter().map(|left| left.fits.len()).max().unwrap_or_default();
        let message = if several.len() > 1 {
            "several choices of overloads fit this call, and nothing here tells them apart".to_owned()
        } else if at_root.form.is_operator() {
            format!("{count} operators `{}` take these operands", operator_shown(&at_root.name))
        } else {
            format!("{count} overloads take this call, and nothing here tells them apart")
        };
        let mut error =
            Diagnostic::error(Code::OverloadAmbiguous, message).with_primary(at_root.site.span, "ambiguous");
        for left in several {
            let checked = &self.uses[left.index as usize];
            if left.index != root {
                error = error.with_secondary(checked.site.span, "several overloads fit here");
            }
            error = self.fits_named(error, checked, &left.fits);
        }
        error
    }

    /// An error with the candidate of each fit named at its declaration.
    pub(super) fn fits_named(&self, mut error: Diagnostic, checked: &Use, fits: &[u32]) -> Diagnostic {
        let mut named: Vec<Declaration> = Vec::new();
        for &fit in fits {
            let Fit { candidate, function, .. } = &checked.fits[fit as usize];
            let Some(index) = *candidate else {
                let name = if checked.nodes.len() == 1 { &*checked.name } else { checked.name.trim_matches('_') };
                let inherited = self.inherited_operator_find(name, function.parameters());
                let span = inherited.and_then(|inherited| declaration_name_span(self.db, inherited.declaration));
                error = span.into_iter().fold(error, |error, span| error.with_secondary(span, "the inherited one"));
                continue;
            };
            let candidate = &checked.candidates[index];
            if !named.contains(&candidate.declaration) {
                named.push(candidate.declaration);
                error = self.candidate_named(error, candidate);
            }
        }
        error
    }

    /// An error with a candidate named at its declaration.
    pub(super) fn candidate_named(&self, error: Diagnostic, candidate: &Candidate) -> Diagnostic {
        let Some(declared) = declaration_name_span(self.db, candidate.declaration) else { return error };
        // Scopes of one file have their candidates at one place.
        let scope = candidate.declaration.file(self.db);
        let label = match scope.is_instance() {
            true => format!("one that may be meant, in `{}`", scope_name_shown(self.db, scope)),
            false => "one that may be meant".to_owned(),
        };
        error.with_secondary(declared, label)
    }
}

/// Whether the parameter at `position` names one whose type only the defaults of untyped arguments say, so that the
/// place wants none, R-261.
fn is_default_bound(db: Db<'_>, checked: &Use, signature: &Signature, position: usize) -> bool {
    let Some(function) = signature.function() else { return false };
    let is_told = |parameter: Type, index: usize| {
        let is_typed = !matches!(checked.arguments.get(index), None | Some(Argument::Untyped | Argument::Group(_)));
        is_typed && function.parameters[index].names(db, parameter)
    };
    let mut named = (0..row_count(signature.parameters.len())).map(|index| Type::parameter(db, index));
    let named = named.find(|&parameter| function.parameters[position].names(db, parameter));
    named.is_some_and(|parameter| {
        signature.type_arguments.is_empty() && !(0..function.parameters.len()).any(|index| is_told(parameter, index))
    })
}

pub(super) fn is_integer(written: Type) -> bool {
    written.as_scalar().is_some_and(Scalar::is_integer)
}

/// Whether two results are one, or the second the first with its pointer writing, R-278.
fn is_read_as(db: Db<'_>, reading: Type, writing: Type) -> bool {
    reading == writing || writing.narrows_to(db, reading)
}

impl Use {
    /// A use that names nothing yet, with nothing to choose from.
    pub(super) fn new(form: UseForm, site: CallSite) -> Self {
        Self {
            form,
            name: UseName::default(),
            candidates: Scratch::new(),
            types: Scratch::new(),
            nodes: Scratch::new(),
            arguments: Scratch::new(),
            site,
            writing: false,
            node: None,
            fits: Scratch::new(),
            is_open: false,
            answers: None,
        }
    }

    /// Whether two of its fits are functions of one owner whose parameters differ, and only where `reading` reads through
    /// a pointer that `writing` writes through.
    fn reads_what_writes(&self, db: Db<'_>, reading: &Fit, writing: &Fit) -> bool {
        let owner = |fit: &Fit| fit.candidate.map(|index| self.candidates[index].owner(db));
        let (read, written) = (&reading.function.parameters(), &writing.function.parameters());
        read != written
            && owner(reading) == owner(writing)
            && read.iter().zip(written.iter()).all(|(&read, &written)| is_read_as(db, read, written))
    }

    /// Whether it indexes, `values[i]`.
    fn is_index(&self, db: Db<'_>) -> bool {
        let Some(first) = self.candidates.first().filter(|_| self.form == UseForm::Method) else { return false };
        matches!(&first.signature.kind, SignatureKind::Attached(attached) if name_text(db, attached.name) == "_[_]")
    }

    /// Whether the `types` that it may give convert as one type does, where of several none does, R-282: one alone, and
    /// the reading and the writing one of an index or of a field of what it views, of which the place takes the one that
    /// writes or reads, R-278.
    fn is_of_one_type(&self, db: Db<'_>, types: &[Type]) -> bool {
        let is_view = || self.form == UseForm::Member || self.is_index(db);
        match types {
            [_] => true,
            &[left, right] => (left.narrows_to(db, right) || right.narrows_to(db, left)) && is_view(),
            _ => false,
        }
    }

    /// The types that its fits give, each once, but for that of a view that cannot be written.
    pub(super) fn results(&self) -> Scratch<Type> {
        self.results_of(false)
    }

    fn results_of(&self, with_unwritable: bool) -> Scratch<Type> {
        let mut results: Scratch<Type> = Scratch::new();
        let is_given = |fit: &&Fit| with_unwritable || !matches!(fit.passing, Passing::Unwritable(_));
        for fit in self.fits.iter().filter(is_given) {
            if !results.contains(&fit.function.result()) {
                results.push(fit.function.result());
            }
        }
        results
    }

    /// The use without its fits, which leaves an empty one behind.
    fn taken(&mut self) -> Self {
        Self {
            form: self.form,
            name: std::mem::take(&mut self.name),
            candidates: self.candidates.taken(),
            types: self.types.taken(),
            nodes: self.nodes.taken(),
            arguments: self.arguments.taken(),
            site: self.site,
            writing: self.writing,
            node: self.node,
            fits: Scratch::unused(),
            is_open: self.is_open,
            answers: None,
        }
    }
}

impl<'uses> FitChooser<'uses> {
    // --------------------------------------------------------------------------------------------- from the root down

    /// The fits left of each use of the tree, those that some choice above takes.
    fn fits_pick(&self, wanted: Option<Wanted>) -> Result<Scratch<Scratch<u32>>, Undecided> {
        let root = *self.tree.last().expect("a tree holds its root");
        if let Some(wanted) = wanted
            && self.gives_unwanted(root, wanted.written)
        {
            return Err(Undecided::Unwanted { fits: self.allowed[self.position(root)].clone() });
        }
        let mut left: Scratch<Scratch<u32>> = self.tree.iter().map(|_| Scratch::new()).collect();
        let mut above = BTreeMap::new();
        left[self.position(root)] = self.fits_for_place(root, wanted);
        for position in (0..self.tree.len()).rev() {
            let index = self.tree[position];
            let checked = &self.uses[index as usize];
            let taken = left[position].taken();
            for (place, &argument) in checked.arguments.iter().enumerate() {
                let Argument::Use(below) = argument else { continue };
                left[self.position(below)] = match taken.as_slice() {
                    &[only] => self.fits_for_place(below, Some(self.wanted_by(index, only, place))),
                    several => self.fits_below(ArgumentOf { index, position: place, below }, several, &mut above),
                };
            }
            left[position] = taken;
        }
        Ok(left)
    }

    /// Whether the place of the root takes none of the several types that it gives. One type alone converts there, or is
    /// the mismatch.
    fn gives_unwanted(&self, root: u32, wanted: Type) -> bool {
        let fits = &self.allowed[self.position(root)];
        let given = |fit: &u32| self.result(root, *fit);
        !fits.iter().any(|fit| self.passes(given(fit), wanted, PlaceKind::Statement))
            && fits.iter().any(|fit| given(fit) != given(&fits[0]))
            && self.fits_converting(root, wanted).is_empty()
    }

    /// The fits of a use whose result its place takes: those of a type that passes, or, where none does and the use
    /// gives one type, that type, which converts; of a reading and writing pair the reading one, R-282.
    fn fits_for_place(&self, index: u32, wanted: Option<Wanted>) -> Scratch<u32> {
        let allowed = &self.allowed[self.position(index)];
        let takes =
            |fit: &u32| wanted.is_none_or(|wanted| self.passes(self.result(index, *fit), wanted.written, wanted.place));
        let mut picked: Scratch<u32> = allowed.iter().copied().filter(takes).collect();
        if picked.is_empty()
            && let Some(wanted) = wanted
        {
            picked = self.fits_converting(index, wanted.written);
        }
        if picked.is_empty() {
            picked.clone_from(allowed);
        }
        if picked.len() < 2 {
            return picked;
        }
        // A parameter that takes both of a pair's types picks neither.
        let is_parameter = wanted.is_some_and(|wanted| wanted.place != PlaceKind::Statement);
        let several = picked.clone();
        picked.retain(|&writing| {
            !several.iter().any(|&reading| {
                self.is_pair(FitPair { index, reading, writing })
                    && (!is_parameter || self.result(index, reading) == self.result(index, writing))
            })
        });
        picked
    }

    /// The fits of an index that gives a reading and a writing view whose result converts into what is wanted, the
    /// reading one's where both do; none of a use that gives other types, R-282.
    fn fits_converting(&self, index: u32, wanted: Type) -> Scratch<u32> {
        let allowed = &self.allowed[self.position(index)];
        let results = self.uses[index as usize].results_of(true);
        if results.len() != 2 || !self.uses[index as usize].is_of_one_type(self.db, &results) {
            return Scratch::new();
        }
        let is_reading = |&result: &Type| results.iter().any(|other| other.narrows_to(self.db, result));
        let mut converting: Scratch<u32> =
            allowed.iter().copied().filter(|&fit| (self.converts)(self.result(index, fit), wanted)).collect();
        if converting.iter().any(|&fit| is_reading(&self.result(index, fit))) {
            converting.retain(|&fit| is_reading(&self.result(index, fit)));
        }
        converting
    }

    /// The fits of an argument that any of several fits of the use around it leaves, less those that a reading one
    /// stands for.
    fn fits_below(
        &self,
        argument: ArgumentOf,
        above: &[u32],
        choices_above: &mut BTreeMap<u32, ChoicesAbove>,
    ) -> Scratch<u32> {
        let ArgumentOf { index, position, below } = argument;
        let mut choices: Scratch<ChoiceAbove> = Scratch::new();
        for &above in above {
            let taken = self.fits_for_place(below, Some(self.wanted_by(index, above, position)));
            choices.extend(taken.iter().map(|&fit| ChoiceAbove { above, below: fit }));
        }
        let mut fits: Scratch<u32> = choices.iter().map(|choice| choice.below).collect();
        fits.sort_unstable();
        fits.dedup();
        choices_above.insert(below, ChoicesAbove { above: index, position, choices });
        let several = fits.clone();
        fits.retain(|&writing| {
            !several.iter().any(|&reading| {
                let pair = FitPair { index: below, reading, writing };
                self.is_pair(pair) && self.is_covered(pair, choices_above)
            })
        });
        fits
    }

    /// Allows only some fits of each use, less those whose arguments no longer give what they take; `false` where a use
    /// is left with none.
    fn allow(&mut self, allowed: Scratch<Scratch<u32>>) -> bool {
        let gave_one: Scratch<u32> = self.tree.iter().map(|&index| u32::from(!self.gives_types_apart(index))).collect();
        self.allowed = allowed;
        self.pairs.borrow_mut().clear();
        self.pairs_covered.borrow_mut().clear();
        for position in 0..self.tree.len() {
            let index = self.tree[position];
            let checked = &self.uses[index as usize];
            let mut fits = self.allowed[position].taken();
            fits.retain(|&fit| {
                checked.arguments.iter().enumerate().all(|(place, &argument)| {
                    let Argument::Use(below) = argument else { return true };
                    let wanted = self.wanted_by(index, fit, place);
                    let position = self.position(below);
                    let passes = |&given: &u32| self.passes(self.result(below, given), wanted.written, wanted.place);
                    !self.allowed[position].is_empty() && gave_one[position] != 0
                        || self.allowed[position].iter().any(passes)
                        || !self.fits_converting(below, wanted.written).is_empty()
                })
            });
            if fits.is_empty() {
                return false;
            }
            self.allowed[position] = fits;
        }
        true
    }

    /// Whether the fits left of a use give several types.
    fn gives_several(&self, index: u32, left: &[Scratch<u32>]) -> bool {
        let fits = &left[self.position(index)];
        fits.iter().any(|&fit| self.result(index, fit) != self.result(index, fits[0]))
    }

    /// Whether the fits of a use give several types before any is dropped.
    fn gives_types_apart(&self, index: u32) -> bool {
        let fits = &self.uses[index as usize].fits;
        fits.iter().any(|fit| fit.function.result() != fits[0].function.result())
    }

    // -------------------------------------------------------------------------------------------- reading and writing

    /// Why the fits left are several: a pair that one parameter takes both of, or derivations that differ.
    fn undecided_find(&self, left: Scratch<Scratch<u32>>) -> Undecided {
        let several: Vec<FitsLeft> = self
            .tree
            .iter()
            .zip(left.iter())
            .filter(|(_, fits)| fits.len() > 1)
            .map(|(&index, fits)| FitsLeft { index, fits: fits.clone() })
            .collect();
        if let [FitsLeft { index, fits }] = several.as_slice() {
            let reads_all = |&&reading: &&u32| {
                fits.iter()
                    .all(|&writing| writing == reading || self.is_pair(FitPair { index: *index, reading, writing }))
            };
            if let Some(&reading) = fits.iter().find(reads_all) {
                return Undecided::Pair { index: *index, reading, fits: fits.clone() };
            }
        }
        Undecided::Several(several)
    }

    /// Whether two fits of a use are a reading and a writing one, and so are the uses below that each leaves: what
    /// `reading` takes stands for all of what `writing` does.
    fn is_pair(&self, pair: FitPair) -> bool {
        if !self.reads_where_writes(pair) {
            return false;
        }
        if let Some(&known) = self.pairs.borrow().get(&pair) {
            return known;
        }
        let checked = &self.uses[pair.index as usize];
        let is_pair = checked.arguments.iter().enumerate().all(|(place, &argument)| {
            let Argument::Use(below) = argument else { return true };
            let [read, written] = [pair.reading, pair.writing].map(|fit| self.wanted_by(pair.index, fit, place));
            if read.written == written.written {
                return true;
            }
            let kept = self.fits_for_place(below, Some(read));
            self.fits_for_place(below, Some(written)).iter().all(|&writing| {
                kept.iter()
                    .any(|&reading| reading == writing || self.is_pair(FitPair { index: below, reading, writing }))
            })
        });
        self.pairs.borrow_mut().insert(pair, is_pair);
        is_pair
    }

    /// Whether two functions of one owner differ only in pointers, R-278, R-282, each parameter's that `writing` writes
    /// read by `reading`.
    fn reads_where_writes(&self, pair: FitPair) -> bool {
        let checked = &self.uses[pair.index as usize];
        let [reading, writing] = [pair.reading, pair.writing].map(|fit| &checked.fits[fit as usize]);
        let (read, written) = (reading.function.result(), writing.function.result());
        checked.reads_what_writes(self.db, reading, writing)
            && (is_read_as(self.db, read, written) || is_read_as(self.db, written, read))
    }

    /// Whether every derivation that takes the pair's writing fit has one with the reading fit that reads wherever it
    /// writes, in the uses around it too. Only the uses that an error names depend on it.
    fn is_covered(&self, pair: FitPair, choices_above: &BTreeMap<u32, ChoicesAbove>) -> bool {
        // One fit above takes both.
        let Some(around) = choices_above.get(&pair.index) else { return false };
        if let Some(&known) = self.pairs_covered.borrow().get(&pair) {
            return known;
        }
        let above_of =
            |fit: u32| around.choices.iter().filter(move |choice| choice.below == fit).map(|choice| choice.above);
        let is_covered = above_of(pair.writing).all(|writing| {
            above_of(pair.reading).any(|reading| {
                let above = FitPair { index: around.above, reading, writing };
                self.stands_for(above, around.position, choices_above)
            })
        });
        self.pairs_covered.borrow_mut().insert(pair, is_covered);
        is_covered
    }

    /// Whether the reading fit of a use stands for its writing one, the two apart at the argument `position` alone. A
    /// parameter that takes both results tells them apart, so where they differ the uses above must differ too.
    fn stands_for(&self, pair: FitPair, position: usize, choices_above: &BTreeMap<u32, ChoicesAbove>) -> bool {
        if !self.reads_where_writes(pair) {
            return false;
        }
        let checked = &self.uses[pair.index as usize];
        let [read, written] = [pair.reading, pair.writing].map(|fit| &checked.fits[fit as usize].function);
        if (0..read.parameters().len())
            .any(|other| other != position && read.parameters()[other] != written.parameters()[other])
        {
            return false;
        }
        Some(&pair.index) == self.tree.last()
            || read.result() == written.result()
            || self.is_covered(pair, choices_above)
    }

    // ------------------------------------------------------------------------------------------------- places and types

    fn position(&self, index: u32) -> usize {
        self.tree.binary_search(&index).expect("a use's argument is in its tree")
    }

    fn result(&self, index: u32, fit: u32) -> Type {
        self.uses[index as usize].fits[fit as usize].function.result()
    }

    /// What a fit of a use wants of its argument.
    fn wanted_by(&self, index: u32, fit: u32, position: usize) -> Wanted {
        let checked = &self.uses[index as usize];
        let place = if checked.form.is_place(position) { PlaceKind::Operand } else { PlaceKind::Argument };
        Wanted { written: checked.fits[fit as usize].function.parameters()[position], place }
    }

    fn passes(&self, given: Type, wanted: Type, place: PlaceKind) -> bool {
        is_passed(self.db, given, Wanted { written: wanted, place })
    }
}

/// Whether a use's value of type `given` passes to a parameter as it is, by the address of a temporary as an operand,
/// R-185.
fn is_passed(db: Db<'_>, given: Type, wanted: Wanted) -> bool {
    let Wanted { written, place } = wanted;
    given == written
        || given.reads_as(db, written)
        || given.is_never(db)
        || place == PlaceKind::Operand && written.pointee(db) == Some((given, false))
}

/// A tree of uses, ascending, and the rows built for the uses before the one being built.
pub(super) struct TreeBuilt<'tree> {
    pub(super) tree: &'tree [u32],
    pub(super) rows: &'tree [u32],
}

impl TreeBuilt<'_> {
    /// The row of a use below, whose index in `BodyChecker::uses` is `waiting`.
    fn row_of(&self, waiting: u32) -> u32 {
        self.rows[self.tree.binary_search(&waiting).expect("a use's argument is in its tree")]
    }
}

/// What `operand_widens` is asked of: the use's form, the types its arguments are given, the parameters of the function
/// and the position of the operand.
pub(super) struct WidenAsk<'ask> {
    pub(super) form: UseForm,
    pub(super) given: &'ask GivenTypes,
    pub(super) parameters: &'ask [Type],
    pub(super) position: usize,
}

/// A value passed as an argument: its row, its node, the parameter it goes to and where, for its declaration.
struct Coerced {
    value: u32,
    node: FoldRef,
    parameter: Type,
    declaration: Declaration,
    position: usize,
}

/// The argument of a use, by the use, its position and the use that stands there.
struct ArgumentOf {
    index: u32,
    position: usize,
    below: u32,
}
