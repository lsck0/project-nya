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
//!    3. `uses_build` writes the one fit left of every use as a row, arguments first, or `undecided_report` says why
//!       several are left.
//!
//! Nothing backtracks: the fits of a use are found once, and narrowing visits each a fixed number of times. A generic
//! candidate has a fit for each choice of the types it binds from arguments that wait, `BINDINGS_MAX` at most.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::calls::{Candidate, CandidateMisfit, Receiver};
use super::integers::Operand;
use super::operators::operator_shown;
use super::{BodyChecker, Db, FunctionSignature, Owner, Place, SignatureKind, Type, declaration_name_span, prelude};
use crate::database::{Declaration, Instance, name_text};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::NodeIndex;

/// What a use writes, which decides how its arguments pass.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UseForm {
    /// `f(x)`, whose arguments are values.
    Call,
    /// `x.f(y)` or `x[y]`, whose first argument is the receiver, R-185.
    Method,
    /// `x + y`, whose operands pass as receivers do, R-192, and join, R-031.
    Operator,
    /// `x << y`, whose left operand keeps its type and never joins the count, R-116.
    Shift,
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

/// An argument of a use, before the choice.
#[derive(Clone, Copy)]
pub(super) enum Argument {
    /// A checked value.
    Value(u32),
    /// A receiver or an operand, reached and not read.
    Place(Receiver),
    /// What takes its type from its parameter: a literal, `.name`, or a function's name.
    Untyped,
    /// An operator that waits for a type, an index of `BodyChecker::open_operators`: `1 << n`, R-116.
    Open(u32),
    /// A use that waits itself, an index of `BodyChecker::uses`.
    Use(u32),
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
/// argument.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Passing {
    /// As it is, read through its pointer, R-283, by its address as a receiver, or a value of `noreturn` as any type.
    Exact,
    /// By a conversion: a `*mut T` as a `*T`, a number widened, a value wrapped.
    Converted,
    /// Only if the argument at this position could be written, which it cannot, so the use is an error.
    Unwritable(u32),
}

/// A candidate that takes a use's arguments: its own compile time arguments, and its function over them.
pub(super) struct Fit {
    pub(super) candidate: usize,
    pub(super) arguments: Vec<Type>,
    pub(super) function: FunctionSignature,
    pub(super) passing: Passing,
}

/// A call or an operator with the functions it may mean.
pub(super) struct Use {
    pub(super) form: UseForm,
    /// The name its functions are found by, an operator's as `operator_key` gives it; empty for a call.
    pub(super) name: String,
    pub(super) candidates: Vec<Candidate>,
    /// The types it gives the parameters written `T: type`, R-084.
    pub(super) types: Vec<Type>,
    pub(super) nodes: Vec<FoldRef>,
    pub(super) arguments: Vec<Argument>,
    pub(super) site: CallSite,
    /// Whether its place demands the writing one of a reading and writing pair, R-278.
    pub(super) writing: bool,
    /// The node whose value it is, where it is an argument of its own.
    pub(super) node: Option<NodeIndex>,
    pub(super) fits: Vec<Fit>,
}

/// The types an argument may have: none for an untyped one, and several for a use whose fits differ in their results.
pub(super) type GivenTypes = Vec<Type>;

/// Where a use's value goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlaceKind {
    Statement,
    Argument,
    /// An operand or a receiver, which passes by its address too.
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
    fits: Vec<u32>,
}

/// Why a tree of uses has no one answer.
enum Undecided {
    /// The place takes none of the several types that the root gives.
    Unwanted { fits: Vec<u32> },
    /// One parameter takes what the reading and what the writing one of a pair gives, R-282.
    Pair { index: u32, reading: u32, fits: Vec<u32> },
    /// Several derivations, by the uses that they differ at.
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
    choices: Vec<ChoiceAbove>,
}

#[derive(Clone, Copy)]
struct ChoiceAbove {
    above: u32,
    below: u32,
}

/// Pass two over the uses below one root, by their indices ascending, so that arguments stand before their use.
struct FitChooser<'uses> {
    db: Db<'uses>,
    uses: &'uses [Use],
    tree: &'uses [u32],
    /// The fits still allowed of each use of `tree`: all, or those whose literals took their defaults.
    allowed: Vec<Vec<u32>>,
    pairs: RefCell<BTreeMap<FitPair, bool>>,
    pairs_covered: RefCell<BTreeMap<FitPair, bool>>,
}

impl BodyChecker<'_> {
    // ------------------------------------------------------------------------------------------------------ pass one

    /// A use over checked arguments: the call where one candidate takes them, or an operand that waits for its place.
    /// `expected` is the type its place is known to want, from which a function binds what its result alone names.
    pub(super) fn use_check(&mut self, mut checked: Use, expected: Option<Type>) -> Operand {
        let given = self.arguments_given(&checked);
        if let Some(refused) = self.count_refused(&checked, &given) {
            return Operand::Checked(refused);
        }
        let mut misfits = Vec::with_capacity(checked.candidates.len());
        checked.fits = self.fits_find(&checked, &given, expected, &mut misfits);
        self.receiver_pair_pick(&mut checked);
        let Some(closest) = checked.fits.first() else {
            self.none_fits_report(&checked, &given, &misfits);
            return Operand::Checked(self.error_expression());
        };
        if let Passing::Unwritable(position) = closest.passing {
            return Operand::Checked(self.unwritable_report(&checked, &given, position as usize));
        }
        let has_waiting = checked.arguments.iter().any(|argument| matches!(argument, Argument::Use(_)));
        let waits = has_waiting || self.shifts_untyped(&checked);
        if checked.fits.len() == 1 && !waits {
            return Operand::Checked(self.use_build(&checked, 0, &[], &[]));
        }
        self.uses.push(checked);
        Operand::Use(self.uses.len() as u32 - 1)
    }

    pub(super) fn arguments_given(&self, checked: &Use) -> Vec<GivenTypes> {
        let arguments = checked.arguments.iter().zip(&checked.nodes);
        let mut given: Vec<GivenTypes> = arguments.map(|(&argument, &node)| self.types_given(argument, node)).collect();
        if self.counts_untyped(checked)
            && let [shifted] = given[0][..]
        {
            given[1].extend(self.scalar_read(shifted).filter(|&shifted| is_integer(shifted)));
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
    pub(super) fn count_type(&self, checked: &Use, position: usize, function: &FunctionSignature) -> Option<Type> {
        let shifted = function.parameters.first().filter(|_| position == 1 && self.counts_untyped(checked))?;
        self.scalar_read(*shifted).filter(|&shifted| is_integer(shifted))
    }

    /// The error of a count that the type of the integer it shifts does not hold.
    fn count_refused(&mut self, checked: &Use, given: &[GivenTypes]) -> Option<u32> {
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

    /// The types an argument has before the choice.
    pub(super) fn types_given(&self, argument: Argument, node: FoldRef) -> GivenTypes {
        match argument {
            Argument::Value(value) => vec![self.type_of(value)],
            Argument::Place(receiver) => vec![self.receiver_type(receiver)],
            Argument::Untyped => self.known_function_type(node).into_iter().collect(),
            Argument::Open(_) => Vec::new(),
            Argument::Use(index) => self.uses[index as usize].results(),
        }
    }

    /// The candidates the arguments fit, those of the first tier that leaves any, and why each other one does not.
    pub(super) fn fits_find(
        &self,
        checked: &Use,
        given: &[GivenTypes],
        expected: Option<Type>,
        misfits: &mut Vec<CandidateMisfit>,
    ) -> Vec<Fit> {
        let mut fits = Vec::new();
        for index in 0..checked.candidates.len() {
            match self.candidate_fits(checked, index, given, expected) {
                Ok(found) => fits.extend(found),
                Err(misfit) => misfits.push(CandidateMisfit { candidate: index, misfit }),
            }
        }
        // A place that demands the writing one of a pair takes no reading one, whether or not its receiver is written.
        let writes = |fit: &Fit| {
            let first = fit.function.parameters.first().and_then(|first| first.pointee(self.db));
            first.is_some_and(|(_, mutable)| mutable)
        };
        if checked.writing && fits.iter().any(writes) {
            fits.retain(writes);
        }
        // An index that nothing writes through takes the reading overload of a pair, R-278, whatever else tells them apart.
        let reads = |fit: &Fit| !writes(fit);
        let is_index = checked.form == UseForm::Method
            && checked.candidates.first().is_some_and(|first| {
                matches!(&first.signature.kind, SignatureKind::Attached(attached) if name_text(self.db, attached.name) == "_[_]")
            });
        if !checked.writing && is_index && fits.iter().any(reads) {
            fits.retain(reads);
        }
        let is_exact = |fit: &Fit| fit.passing == Passing::Exact;
        if fits.iter().any(is_exact) {
            fits.retain(is_exact);
            return fits;
        }
        if let Some(joined) = self.operands_join(checked.form, given) {
            let candidates = 0..checked.candidates.len();
            let found = candidates.filter_map(|index| self.candidate_fits(checked, index, &joined, expected).ok());
            let mut joined_fits: Vec<Fit> =
                found.flatten().filter(|fit| self.takes_joined(fit, given, &joined)).collect();
            if joined_fits.iter().any(is_exact) {
                joined_fits.retain(is_exact);
                return joined_fits;
            }
            // A candidate that takes the operands as they are is not counted a second time for the joined ones.
            joined_fits.retain(|joined| {
                !fits.iter().any(|fit| fit.candidate == joined.candidate && fit.passing <= joined.passing)
            });
            fits.extend(joined_fits);
        }
        // An operator that only a literal's class brings fits exactly or not at all, R-192.
        fits.retain(|fit| !self.is_brought_by_literal(checked, fit.candidate, given));
        let is_converted = |fit: &Fit| fit.passing == Passing::Converted;
        if fits.iter().any(is_converted) {
            fits.retain(is_converted);
        }
        fits
    }

    /// Whether a fit takes two joined operands as they are but for a pointer that narrows, since joining widened them
    /// already, and writes through none that it widened, which stands in a temporary and is no `mut` place, R-185.
    fn takes_joined(&self, fit: &Fit, given: &[GivenTypes], joined: &[GivenTypes]) -> bool {
        let pointee = |written: Type| written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        fit.function.parameters.iter().enumerate().all(|(position, &parameter)| {
            let is_written = parameter.pointee(self.db).is_some_and(|(_, mutable)| mutable);
            let is_widened = joined[position] != given[position];
            pointee(joined[position][0]) == pointee(parameter) && !(is_written && is_widened)
        })
    }

    /// The types of two operands joined into the one that the other widens to, R-031, or into the reading pointer of a
    /// `*mut T` beside a `*T`, R-283; `None` where either has no one type or neither widens.
    fn operands_join(&self, form: UseForm, given: &[GivenTypes]) -> Option<[GivenTypes; 2]> {
        let [left, right] = given else { return None };
        let (&[left], &[right]) = (left.as_slice(), right.as_slice()) else { return None };
        if form != UseForm::Operator {
            return None;
        }
        if left.narrows_to(self.db, right) || right.narrows_to(self.db, left) {
            let reading = if left.narrows_to(self.db, right) { right } else { left };
            return Some([vec![reading], vec![reading]]);
        }
        let [left_read, right_read] = [left, right].map(|written| self.scalar_read(written).unwrap_or(written));
        if left_read.widens_to(right_read) {
            return Some([vec![right_read], vec![right]]);
        }
        right_read.widens_to(left_read).then(|| [vec![left], vec![left_read]])
    }

    /// The scalar a value is or points to.
    pub(super) fn scalar_read(&self, written: Type) -> Option<Type> {
        let read = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        read.as_scalar().map(|_| read)
    }

    /// Whether the operand at `position` may widen into a parameter of a function: never the value a shift moves, R-116,
    /// and never either of two scalars that join in neither direction, R-192.
    pub(super) fn operand_widens(
        &self,
        form: UseForm,
        given: &[GivenTypes],
        parameters: &[Type],
        position: usize,
    ) -> bool {
        if form == UseForm::Shift {
            return position > 0;
        }
        if form != UseForm::Operator || given.len() != 2 {
            return true;
        }
        let other = match given[1 - position].as_slice() {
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
    pub(super) fn is_brought_by_literal(&self, checked: &Use, candidate: usize, given: &[GivenTypes]) -> bool {
        if !checked.form.is_operator() || given.iter().all(Vec::is_empty) {
            return false;
        }
        let Some(Owner::Scalar(owner)) = checked.candidates[candidate].owner(self.db) else { return false };
        let owner = Type::scalar(owner);
        !given.iter().flatten().any(|&written| self.scalar_read(written) == Some(owner))
    }

    /// Of functions of one name that differ in their receiver's pointer, whose results are no reading and writing pair,
    /// the one that the receiver's place picks, R-194: `walk` over a `mut` array gives `*mut` entries.
    fn receiver_pair_pick(&self, checked: &mut Use) {
        if checked.form != UseForm::Method || checked.fits.len() < 2 {
            return;
        }
        let picks = |reading: &Fit, writing: &Fit| {
            let [read, written] = [reading, writing].map(|fit| &fit.function);
            let (Some((&read_first, read_rest)), Some((&written_first, written_rest))) =
                (read.parameters.split_first(), written.parameters.split_first())
            else {
                return false;
            };
            written_first.narrows_to(self.db, read_first)
                && read_rest == written_rest
                && !is_read_as(self.db, read.result, written.result)
                && !is_read_as(self.db, written.result, read.result)
        };
        let is_dropped: Vec<bool> =
            checked.fits.iter().map(|reading| checked.fits.iter().any(|writing| picks(reading, writing))).collect();
        let mut dropped = is_dropped.into_iter();
        checked.fits.retain(|_| dropped.next() != Some(true));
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
            return self.shift_untyped_report(root);
        }
        let tree = self.uses_below(root);
        let wanted = expected.map(|written| Wanted { written, place: PlaceKind::Statement });
        match self.fits_choose(&tree, wanted) {
            Ok(chosen) => {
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
                self.undecided_report(root, expected, &mistake)
            }
        }
    }

    /// The one type a root gives where its place takes neither it nor a conversion of it, which no choice below mends.
    fn root_unwanted(&self, root: u32, expected: Option<Type>) -> Option<Undecided> {
        let checked = &self.uses[root as usize];
        let [given] = checked.results()[..] else { return None };
        let passes = given.is_never(self.db) || self.value_bind(expected?, given, &mut Vec::new()).is_some();
        (!passes).then(|| Undecided::Unwanted { fits: (0..checked.fits.len() as u32).collect() })
    }

    /// The uses of a tree, ascending: an argument was added before the use it stands in.
    fn uses_below(&self, root: u32) -> Vec<u32> {
        let mut tree = vec![root];
        let mut next = 0;
        while let Some(&index) = tree.get(next) {
            let arguments = &self.uses[index as usize].arguments;
            tree.extend(arguments.iter().filter_map(|argument| match argument {
                Argument::Use(below) => Some(*below),
                _ => None,
            }));
            next += 1;
        }
        tree.sort_unstable();
        tree
    }

    /// The one fit left of each use of a tree.
    fn fits_choose(&self, tree: &[u32], wanted: Option<Wanted>) -> Result<Vec<u32>, Undecided> {
        let mut chooser = FitChooser::new(self.db, &self.uses, tree);
        let mut left = chooser.fits_pick(wanted)?;
        if left.iter().any(|fits| fits.len() > 1)
            && self.literals_default(&mut chooser, &left)
            && let Ok(defaulted) = chooser.fits_pick(wanted)
        {
            left = defaulted;
        }
        if left.iter().all(|fits| fits.len() == 1) {
            return Ok(left.into_iter().map(|fits| fits[0]).collect());
        }
        Err(chooser.undecided_find(left))
    }

    /// Allows only the fits in which every literal that tells the fits left apart takes its default type, R-261, all
    /// over the expression at once. `false` where a value of a known type tells some apart, where no literal does, and
    /// where no derivation is left.
    fn literals_default(&self, chooser: &mut FitChooser<'_>, left: &[Vec<u32>]) -> bool {
        let mut allowed = left.to_vec();
        let mut has_default = false;
        for (position, fits) in left.iter().enumerate().filter(|(_, fits)| fits.len() > 1) {
            let index = chooser.tree[position];
            let checked = &self.uses[index as usize];
            let parameter = |fit: u32, argument: usize| checked.fits[fit as usize].function.parameters[argument];
            for (place, (&argument, &node)) in checked.arguments.iter().zip(&checked.nodes).enumerate() {
                if fits.iter().all(|&fit| parameter(fit, place) == parameter(fits[0], place)) {
                    continue;
                }
                match argument {
                    Argument::Value(_) | Argument::Place(_) => return false,
                    Argument::Use(below) if chooser.gives_several(below, left) => {}
                    Argument::Use(_) => return false,
                    Argument::Open(_) => {}
                    Argument::Untyped => {
                        let Some(default) = self.literal_default(node) else { continue };
                        has_default = true;
                        // A count takes the type of the integer it shifts, R-116.
                        let follows_shifted = |fit: u32| {
                            checked.form == UseForm::Shift
                                && place == 1
                                && self.scalar_read(parameter(fit, 0)).is_some_and(is_integer)
                        };
                        allowed[position].retain(|&fit| {
                            let written = parameter(fit, place);
                            written == default || self.scalar_read(written) == Some(default) || follows_shifted(fit)
                        });
                    }
                }
            }
        }
        has_default && chooser.allow(allowed)
    }

    // ------------------------------------------------------------------------------------------------- the call's rows

    /// The rows of every use of a tree, arguments first, by the fit chosen of each; the value of the root.
    fn uses_build(&mut self, tree: &[u32], chosen: &[u32]) -> u32 {
        let mut built: Vec<u32> = Vec::with_capacity(tree.len());
        for (&index, &fit) in tree.iter().zip(chosen) {
            let fits = std::mem::take(&mut self.uses[index as usize].fits);
            let checked = Use { fits, ..self.uses[index as usize].taken() };
            built.push(self.use_build(&checked, fit as usize, tree, &built));
        }
        *built.last().expect("a tree holds its root")
    }

    /// The call of one fit: each argument as its parameter takes it, a use among them by the row `built` for it.
    fn use_build(&mut self, checked: &Use, fit: usize, tree: &[u32], built: &[u32]) -> u32 {
        let Fit { candidate, arguments, function, .. } = &checked.fits[fit];
        let mut passed = Vec::with_capacity(checked.arguments.len());
        for (position, &argument) in checked.arguments.iter().enumerate() {
            let (node, parameter) = (checked.nodes[position], function.parameters[position]);
            let is_place = checked.form.is_place(position);
            passed.push(match argument {
                Argument::Value(value) => {
                    let declaration = checked.candidates[*candidate].declaration;
                    self.argument_coerce(value, node, parameter, declaration, position);
                    value
                }
                Argument::Place(receiver) => self.receiver_value(receiver, parameter),
                Argument::Use(below) => {
                    let below = tree.binary_search(&below).expect("a use's argument is in its tree");
                    let value = built[below];
                    if is_place {
                        self.use_place_value(value, node, parameter)
                    } else {
                        let declaration = checked.candidates[*candidate].declaration;
                        self.argument_coerce(value, node, parameter, declaration, position);
                        value
                    }
                }
                Argument::Open(open) => self.open_operator_check(open, Some(parameter)),
                Argument::Untyped => match self.count_type(checked, position, function) {
                    Some(shifted) => {
                        let count = self.fold_check(node, Some(shifted));
                        self.use_place_value(count, node, parameter)
                    }
                    None => self.untyped_argument_value(node, parameter, is_place),
                },
            });
        }
        let candidate = &checked.candidates[*candidate];
        self.seen_at(checked.site.named).uses(checked.site.span, Target::Declaration(candidate.declaration));
        let instance = Instance::new(self.db, candidate.declaration, arguments.clone());
        let called = self.call_push(instance, function, &passed, checked.site.trap);
        if let Some(node) = checked.node {
            self.seen_at(node).typed(|| self.view.span(node), self.type_of(called));
        }
        self.path_ended |= self.type_of(called).is_never(self.db);
        called
    }

    /// A checked argument into its parameter's type, a mismatch naming the parameter.
    fn argument_coerce(
        &mut self,
        value: u32,
        node: FoldRef,
        parameter: Type,
        declaration: Declaration,
        position: usize,
    ) {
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

    /// A shift of an untyped number that is a whole statement, R-116: no place gives it a type, whichever of the shifts
    /// that a program declares it means.
    fn shift_untyped_report(&mut self, root: u32) -> u32 {
        let checked = &self.uses[root as usize];
        let number = checked.nodes[0];
        let written = self.tree_written(number).filter(|_| self.number_fits(number, Scalar::U64));
        let error = self.shift_untyped_error(checked.site.named, written);
        let core = prelude(self.db);
        let is_declared = |&fit: &u32| {
            let candidate = &checked.candidates[checked.fits[fit as usize].candidate];
            Some(candidate.declaration.file(self.db)) != core
        };
        let declared: Vec<u32> = (0..checked.fits.len() as u32).filter(is_declared).collect();
        let error = self.fits_named(error, checked, &declared);
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The root gives several types and its place wants another, R-282.
    fn unwanted_error(&self, root: u32, fits: &[u32], expected: Option<Type>) -> Diagnostic {
        let checked = &self.uses[root as usize];
        let mut given: Vec<String> = Vec::new();
        for &fit in fits {
            let result = format!("`{}`", self.name(checked.fits[fit as usize].function.result));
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
        let result = self.name(checked.fits[reading as usize].function.result);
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
            let candidate = &checked.candidates[checked.fits[fit as usize].candidate];
            if !named.contains(&candidate.declaration) {
                named.push(candidate.declaration);
                error = self.candidate_named(error, candidate);
            }
        }
        error
    }

    /// An error with a candidate named at its declaration.
    pub(super) fn candidate_named(&self, error: Diagnostic, candidate: &Candidate) -> Diagnostic {
        match declaration_name_span(self.db, candidate.declaration) {
            Some(declared) => error.with_secondary(declared, "one that may be meant"),
            None => error,
        }
    }
}

pub(super) fn is_integer(written: Type) -> bool {
    written.as_scalar().is_some_and(Scalar::is_integer)
}

/// Whether two results are one, or the second the first with its pointer writing, R-278.
fn is_read_as(db: Db<'_>, reading: Type, writing: Type) -> bool {
    reading == writing || writing.narrows_to(db, reading)
}

impl Use {
    /// The types that its fits give, each once.
    pub(super) fn results(&self) -> GivenTypes {
        let mut results: Vec<Type> = Vec::new();
        for fit in &self.fits {
            if !results.contains(&fit.function.result) {
                results.push(fit.function.result);
            }
        }
        results
    }

    /// The use without its fits, which leaves an empty one behind.
    fn taken(&mut self) -> Self {
        Self {
            form: self.form,
            name: std::mem::take(&mut self.name),
            candidates: std::mem::take(&mut self.candidates),
            types: std::mem::take(&mut self.types),
            nodes: std::mem::take(&mut self.nodes),
            arguments: std::mem::take(&mut self.arguments),
            site: self.site,
            writing: self.writing,
            node: self.node,
            fits: Vec::new(),
        }
    }
}

impl<'uses> FitChooser<'uses> {
    fn new(db: Db<'uses>, uses: &'uses [Use], tree: &'uses [u32]) -> Self {
        let allowed = tree.iter().map(|&index| (0..uses[index as usize].fits.len() as u32).collect()).collect();
        Self { db, uses, tree, allowed, pairs: RefCell::default(), pairs_covered: RefCell::default() }
    }

    // --------------------------------------------------------------------------------------------- from the root down

    /// The fits left of each use of the tree, those that some choice above takes.
    fn fits_pick(&self, wanted: Option<Wanted>) -> Result<Vec<Vec<u32>>, Undecided> {
        let root = *self.tree.last().expect("a tree holds its root");
        if let Some(wanted) = wanted
            && self.gives_unwanted(root, wanted.written)
        {
            return Err(Undecided::Unwanted { fits: self.allowed[self.position(root)].clone() });
        }
        let mut left: Vec<Vec<u32>> = vec![Vec::new(); self.tree.len()];
        let mut above = BTreeMap::new();
        left[self.position(root)] = self.fits_for_place(root, wanted);
        for position in (0..self.tree.len()).rev() {
            let index = self.tree[position];
            let checked = &self.uses[index as usize];
            let taken = std::mem::take(&mut left[position]);
            for (place, &argument) in checked.arguments.iter().enumerate() {
                let Argument::Use(below) = argument else { continue };
                left[self.position(below)] = match taken.as_slice() {
                    &[only] => self.fits_for_place(below, Some(self.wanted_by(index, only, place))),
                    several => self.fits_below(index, place, below, several, &mut above),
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
    }

    /// The fits of a use whose result its place takes: those of a type that passes, or, where none does and the use
    /// gives one type, that type, which converts; of a reading and writing pair the reading one, R-282.
    fn fits_for_place(&self, index: u32, wanted: Option<Wanted>) -> Vec<u32> {
        let allowed = &self.allowed[self.position(index)];
        let takes =
            |fit: &u32| wanted.is_none_or(|wanted| self.passes(self.result(index, *fit), wanted.written, wanted.place));
        let mut picked: Vec<u32> = allowed.iter().copied().filter(takes).collect();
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

    /// The fits of an argument that any of several fits of the use around it leaves, less those that a reading one
    /// stands for.
    fn fits_below(
        &self,
        index: u32,
        position: usize,
        below: u32,
        above: &[u32],
        choices_above: &mut BTreeMap<u32, ChoicesAbove>,
    ) -> Vec<u32> {
        let mut choices = Vec::new();
        for &above in above {
            let taken = self.fits_for_place(below, Some(self.wanted_by(index, above, position)));
            choices.extend(taken.into_iter().map(|fit| ChoiceAbove { above, below: fit }));
        }
        let mut fits: Vec<u32> = choices.iter().map(|choice| choice.below).collect();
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
    fn allow(&mut self, allowed: Vec<Vec<u32>>) -> bool {
        let gave_one: Vec<bool> = self.tree.iter().map(|&index| !self.gives_types_apart(index)).collect();
        self.allowed = allowed;
        self.pairs.borrow_mut().clear();
        self.pairs_covered.borrow_mut().clear();
        for position in 0..self.tree.len() {
            let index = self.tree[position];
            let checked = &self.uses[index as usize];
            let mut fits = std::mem::take(&mut self.allowed[position]);
            fits.retain(|&fit| {
                checked.arguments.iter().enumerate().all(|(place, &argument)| {
                    let Argument::Use(below) = argument else { return true };
                    let wanted = self.wanted_by(index, fit, place);
                    let position = self.position(below);
                    let passes = |&given: &u32| self.passes(self.result(below, given), wanted.written, wanted.place);
                    !self.allowed[position].is_empty() && gave_one[position]
                        || self.allowed[position].iter().any(passes)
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
    fn gives_several(&self, index: u32, left: &[Vec<u32>]) -> bool {
        let fits = &left[self.position(index)];
        fits.iter().any(|&fit| self.result(index, fit) != self.result(index, fits[0]))
    }

    /// Whether the fits of a use give several types before any is dropped.
    fn gives_types_apart(&self, index: u32) -> bool {
        let fits = &self.uses[index as usize].fits;
        fits.iter().any(|fit| fit.function.result != fits[0].function.result)
    }

    // -------------------------------------------------------------------------------------------- reading and writing

    /// Why the fits left are several: a pair that one parameter takes both of, or derivations that differ.
    fn undecided_find(&self, left: Vec<Vec<u32>>) -> Undecided {
        let several: Vec<FitsLeft> = self
            .tree
            .iter()
            .zip(left)
            .filter(|(_, fits)| fits.len() > 1)
            .map(|(&index, fits)| FitsLeft { index, fits })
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
        let owner = |fit: &Fit| checked.candidates[fit.candidate].owner(self.db);
        let (read, written) = (&reading.function, &writing.function);
        read.parameters != written.parameters
            && owner(reading) == owner(writing)
            && read
                .parameters
                .iter()
                .zip(&written.parameters)
                .all(|(&read, &written)| is_read_as(self.db, read, written))
            && (is_read_as(self.db, read.result, written.result) || is_read_as(self.db, written.result, read.result))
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
        if (0..read.parameters.len())
            .any(|other| other != position && read.parameters[other] != written.parameters[other])
        {
            return false;
        }
        Some(&pair.index) == self.tree.last() || read.result == written.result || self.is_covered(pair, choices_above)
    }

    // ------------------------------------------------------------------------------------------------- places and types

    fn position(&self, index: u32) -> usize {
        self.tree.binary_search(&index).expect("a use's argument is in its tree")
    }

    fn result(&self, index: u32, fit: u32) -> Type {
        self.uses[index as usize].fits[fit as usize].function.result
    }

    /// What a fit of a use wants of its argument.
    fn wanted_by(&self, index: u32, fit: u32, position: usize) -> Wanted {
        let checked = &self.uses[index as usize];
        let place = if checked.form.is_place(position) { PlaceKind::Operand } else { PlaceKind::Argument };
        Wanted { written: checked.fits[fit as usize].function.parameters[position], place }
    }

    fn passes(&self, given: Type, wanted: Type, place: PlaceKind) -> bool {
        is_passed(self.db, given, wanted, place == PlaceKind::Operand)
    }
}

/// Whether a use's value of type `given` passes to a parameter as it is, by the address of a temporary as an operand,
/// R-185.
pub(super) fn is_passed(db: Db<'_>, given: Type, wanted: Type, is_place: bool) -> bool {
    given == wanted
        || given.reads_as(db, wanted)
        || given.is_never(db)
        || is_place && wanted.pointee(db) == Some((given, false))
}
