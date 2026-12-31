//! P2's brute-force overload resolver, R-186, R-282, and the seeded generator of the cases it judges, each a complete
//! program: the oracle of the `overload` fuzz target. It is derived from the requirements' text alone and shares
//! nothing with `frontend::check::uses`: it enumerates every assignment of candidates to an expression's calls and judges
//! each derivation. `oracle.rs` names it among the oracles outside the checker.

use std::collections::BTreeSet;

use harness::not_supported;
use harness::sim::{Random, Seed};

/// A candidate of an overload set, declared in the case's scope `main`: the name it declares, its parameters by name
/// and type text, its result type's text, the label its body prints before it returns, and the text an error naming
/// it gives, R-140: `main.<name>: fn(<parameter>: <type>, ...) -> <result>`, each type declared in `main` written
/// with its scope path, `main.Transform`, a core scalar bare, `u32`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Candidate {
    pub label: String,
    pub name: String,
    pub parameters: Vec<(String, String)>,
    pub result: String,
    pub display: String,
}

/// A node of the expression a statement resolves, by its index in `OverloadSet::nodes`. A call's name also writes the
/// uses whose candidates come with their operands: `(_ <+> _)` is the operator over two operands, whose candidates are
/// named so when free and `Price.(_ <+> _)` when attached, and `.scale` is a call on its first argument as the
/// receiver, of the candidates `Price.scale`.
///
/// - `Call`: A call of the overload set `name`, its arguments node indices, left to right.
/// - `Local`: A local of `main`, declared before the statement with this type's text, by `let mut` when `mutable`.
/// - `Literal`: An untyped integer literal, R-261.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum OverloadNode {
    Call { name: String, arguments: Vec<u32> },
    Local { name: String, type_text: String, mutable: bool },
    Literal { value: u64 },
}

/// The overload sets of a case and the one statement over them: `let chosen: <expected> = <root>;`, or
/// `let chosen := <root>;` when nothing is expected.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverloadSet {
    pub candidates: Vec<Candidate>,
    pub nodes: Vec<OverloadNode>,
    pub root: u32,
    pub expected: Option<String>,
}

/// A generated overload case and its complete program: the result types, each candidate printing its label, and
/// `main` holding the statement on one line.
///
/// - `pub`: The 1-based line of the statement.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverloadCase {
    pub set: OverloadSet,
    pub source: String,
    pub statement_line: u32,
}

/// The brute-force resolver's answer over every assignment of candidates to the call nodes, widening, literal
/// classes, defaults and the per-node conversion tier of R-282 included.
///
/// - `Unique`: The one derivation: the candidate each call node takes, in evaluation order, arguments left to right
///   before the call they feed, R-326, which is the order the program prints the candidates' labels.
/// - `Error`: No derivation or several: the candidates the errors name, ascending. With none, the union over every node
///   that no candidate fits though each of its arguments resolves, each an error of its own, R-142, R-282, a node whose
///   only fit needs a `*mut` its value cannot give adding none; with several, the candidates of every node where two
///   derivations differ, R-282, so one root candidate reached by two choices below it names those choices. A shift of
///   an untyped literal that is the whole expression of a statement without a type names every shift that fits, one or
///   several, R-116.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Resolution {
    Unique(Vec<u32>),
    Error { candidates: Vec<u32> },
}

/// The answer, and how it was reached.
///
/// - `pub`: Some operator of the one answer took its candidate by joining its operand types: two widths, R-031, or a
///   `*mut T` and a `*T`, which "join as `*T`, as R-031 joins widths", R-283.
/// - `pub`: Some call node of the one answer fitted only through the second tier, R-282. A conversion of the root into
///   the expected type happens at the statement, not at a node, and is not counted.
/// - `pub`: The answer is unique and an untyped literal is an argument of some call node, R-261.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Judged {
    pub resolution: Resolution,
    pub joined: bool,
    pub converted: bool,
    pub literal: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Base<'a> {
    Integer { signed: bool, bits: u32 },
    Boolean,
    Struct(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pointer {
    None,
    Read,
    Write,
}

/// A type of the model: a base, itself or behind one pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Type<'a> {
    pointer: Pointer,
    base: Base<'a>,
}

/// An untyped integer with nothing else to decide is an `s32`, R-261.
const DEFAULT_INTEGER: Base<'static> = Base::Integer { signed: true, bits: 32 };

impl<'a> Base<'a> {
    fn parse(text: &'a str) -> Base<'a> {
        if text.starts_with(['?', 'f', '*']) {
            // An option, a float or a pointer to a pointer, with P6's overloads by result.
            not_supported("P6");
        }
        if text == "b8" {
            return Base::Boolean;
        }
        let integer = text.strip_prefix('u').map(|bits| (false, bits));
        let integer = integer.or_else(|| text.strip_prefix('s').map(|bits| (true, bits)));
        if let Some((signed, bits)) = integer
            && let Ok(bits @ (8 | 16 | 32 | 64 | 128)) = bits.parse()
        {
            return Base::Integer { signed, bits };
        }
        assert!(text.starts_with(|first: char| first.is_ascii_uppercase()), "`{text}` names no type of the model");
        Base::Struct(text)
    }

    fn is_integer(self) -> bool {
        matches!(self, Base::Integer { .. })
    }

    fn is_scalar(self) -> bool {
        !matches!(self, Base::Struct(_))
    }

    /// R-031: the same signedness and more bits, or an unsigned integer into a strictly wider signed one.
    fn widens_to(self, wider: Base) -> bool {
        match (self, wider) {
            (Base::Integer { signed: from, bits }, Base::Integer { signed: to, bits: bits_wider }) => {
                bits < bits_wider && (from == to || to)
            }
            _ => false,
        }
    }

    /// R-282: whether the two are scalars of which neither widens to the other.
    fn is_apart(self, other: Base) -> bool {
        let widens = self.widens_to(other) || other.widens_to(self);
        self.is_scalar() && other.is_scalar() && self != other && !widens
    }

    /// R-261: whether an untyped integer of this value is exactly a value of the type.
    fn holds(self, value: u64) -> bool {
        match self {
            Base::Integer { signed, bits } => u128::from(value) <= u128::MAX >> (128 - bits + u32::from(signed)),
            Base::Boolean | Base::Struct(_) => false,
        }
    }
}

impl<'a> Type<'a> {
    fn parse(text: &'a str) -> Type<'a> {
        if let Some(target) = text.strip_prefix("*mut ") {
            Type { pointer: Pointer::Write, base: Base::parse(target) }
        } else if let Some(target) = text.strip_prefix('*') {
            Type { pointer: Pointer::Read, base: Base::parse(target) }
        } else {
            Type { pointer: Pointer::None, base: Base::parse(text) }
        }
    }

    fn value(base: Base<'a>) -> Type<'a> {
        Type { pointer: Pointer::None, base }
    }

    /// The type itself, or a pointer read where its target is wanted, which is first tier, R-283.
    fn fits_exactly(self, wanted: Type) -> bool {
        self == wanted || wanted == Type::value(self.base)
    }

    /// The conversions of the second tier in this model, R-186: `*mut T` to `*T`, and widening, of a value or of one
    /// read through its pointer.
    fn converts_to(self, wanted: Type, widening: bool) -> bool {
        let narrows = self.pointer == Pointer::Write && wanted.pointer == Pointer::Read && self.base == wanted.base;
        narrows || widening && wanted.pointer == Pointer::None && self.base.widens_to(wanted.base)
    }

    /// Equal but for the mutability of a pointer, R-282.
    fn differs_in_mutability_at_most(self, other: Type) -> bool {
        self.base == other.base && (self.pointer == Pointer::None) == (other.pointer == Pointer::None)
    }
}

/// A candidate read into types. `symbol` is its name without the owner it is attached to, R-185.
struct Signature<'a> {
    name: &'a str,
    owner: Option<Base<'a>>,
    symbol: &'a str,
    parameters: Vec<Type<'a>>,
    result: Type<'a>,
}

impl<'a> Signature<'a> {
    fn from_candidate(candidate: &'a Candidate) -> Signature<'a> {
        let name = candidate.name.as_str();
        let (owner, symbol) = match name.split_once('.') {
            Some((owner, symbol)) if !name.starts_with('(') => (Some(Base::parse(owner)), symbol),
            _ => (None, name),
        };
        let parameters = candidate.parameters.iter().map(|(_, text)| Type::parse(text)).collect();
        Signature { name, owner, symbol, parameters, result: Type::parse(&candidate.result) }
    }

    /// R-185: "An attached function whose first parameter is not of the type is an associated function", and a call
    /// through a receiver "finds no attachment" on one.
    fn is_associated(&self) -> bool {
        self.owner.is_some() && self.parameters.first().map(|first| first.base) != self.owner
    }

    /// R-282: whether the two differ only in pointer mutability and this one "reads wherever another writes".
    fn reads_where_writes(&self, writing: &Signature) -> bool {
        self.name == writing.name
            && self.parameters.len() == writing.parameters.len()
            && self.parameters != writing.parameters
            && self.result.differs_in_mutability_at_most(writing.result)
            && self.parameters.iter().zip(&writing.parameters).all(|(reads, writes)| {
                reads == writes
                    || reads.base == writes.base && (reads.pointer, writes.pointer) == (Pointer::Read, Pointer::Write)
            })
    }
}

/// What a call node writes, which decides its candidates and how its arguments pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use<'a> {
    Name(&'a str),
    Receiver(&'a str),
    Operator(&'a str),
}

impl<'a> Use<'a> {
    fn from_name(name: &'a str) -> Use<'a> {
        if name.starts_with('(') {
            Use::Operator(name)
        } else if let Some(symbol) = name.strip_prefix('.') {
            Use::Receiver(symbol)
        } else {
            Use::Name(name)
        }
    }

    /// R-116: a shift's right operand never joins its left, which keeps its type in every tier.
    fn is_shift(self) -> bool {
        matches!(self, Use::Operator("(_ << _)" | "(_ >> _)"))
    }

    /// R-192: an operand passes as a receiver does; "a call's arguments never get an automatic `&`".
    fn passes_as_receiver(self, position: usize) -> bool {
        match self {
            Use::Name(_) => false,
            Use::Receiver(_) => position == 0,
            Use::Operator(_) => true,
        }
    }
}

/// How far a candidate may go to fit a node.
///
/// - `Joining`: Two operand types joined into one, R-031: still no conversion of the second tier, but "an operator over
///   exactly the two types fits before they join", R-282.
/// - `Demanding`: No tier of the language: the second one with every value able to give a `*mut`. A candidate that fits
///   only here is "the only fit needs a `*mut` the value cannot give", R-282, whose error names the value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    Exact,
    Joining,
    Converting,
    Demanding,
}

/// An argument of a node in one derivation.
///
/// - `mutable_place`: A `let mut` local, which alone gives an `&mut`, R-185.
/// - `several`: Its set holds several types, so it "fits only exactly", R-282.
/// - `widened`: Widened into a temporary by joining, so no `*mut` to it is one "the value cannot give".
#[derive(Clone, Copy)]
struct Argument<'a> {
    kind: ArgumentKind<'a>,
    mutable_place: bool,
    several: bool,
    widened: bool,
}

/// How an argument is passed to a parameter: as a receiver does, and whether it may widen.
#[derive(Clone, Copy)]
struct Passing {
    as_receiver: bool,
    widening: bool,
}

/// What a candidate is asked: the use that is written and the tier it may fit at.
#[derive(Clone, Copy)]
struct Asked<'a> {
    written: Use<'a>,
    tier: Tier,
}

#[derive(Clone, Copy)]
enum ArgumentKind<'a> {
    Known(Type<'a>),
    Literal(u64),
}

impl<'a> Argument<'a> {
    /// A value in a temporary, R-185: no `mut` place, one type.
    fn held_in_temporary(base: Base<'a>) -> Argument<'a> {
        Argument { kind: ArgumentKind::Known(Type::value(base)), mutable_place: false, several: false, widened: false }
    }

    /// An operand that joining widened, R-031.
    fn widened(base: Base<'a>) -> Argument<'a> {
        Argument { widened: true, ..Argument::held_in_temporary(base) }
    }

    fn known(&self) -> Option<Type<'a>> {
        match self.kind {
            ArgumentKind::Known(known) => Some(known),
            ArgumentKind::Literal(_) => None,
        }
    }

    fn fits(&self, parameter: Type, tier: Tier, passing: Passing) -> bool {
        let Passing { as_receiver, widening } = passing;
        let gives_writing = self.mutable_place || tier == Tier::Demanding && !self.widened;
        // R-185: a receiver gives `&` of itself, in a temporary where it is no place, and `&mut` from a `mut` place.
        let gives_pointer = as_receiver
            && match parameter.pointer {
                Pointer::None => false,
                Pointer::Read => true,
                Pointer::Write => gives_writing,
            };
        let known = match self.kind {
            ArgumentKind::Literal(value) => {
                return parameter.base.holds(value) && (parameter.pointer == Pointer::None || gives_pointer);
            }
            ArgumentKind::Known(known) => known,
        };
        let same_base = known.base == parameter.base;
        if known.fits_exactly(parameter) || known.pointer == Pointer::None && same_base && gives_pointer {
            return true;
        }
        let only_reads = (known.pointer, parameter.pointer) == (Pointer::Read, Pointer::Write) && same_base;
        tier == Tier::Demanding && only_reads
            || matches!(tier, Tier::Converting | Tier::Demanding)
                && !self.several
                && known.converts_to(parameter, widening)
    }
}

/// One way to resolve a subexpression: the candidate of every call node in it, in evaluation order, R-326. The nodes
/// stand in one order in every derivation of an expression.
///
/// - `result`: `None` for an untyped literal.
#[derive(Clone, PartialEq)]
struct Derivation<'a> {
    choices: Vec<Choice>,
    result: Option<Type<'a>>,
    joined: bool,
    converted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Choice {
    node: u32,
    candidate: u32,
}

/// A candidate of a use.
///
/// - `by_literal_alone`: Only an untyped literal beside an operand of a known type brings it, so it fits "exactly or
///   not at all" and the error of a node nothing fits does not name it, R-192.
#[derive(Clone, Copy)]
struct Brought {
    candidate: u32,
    by_literal_alone: bool,
}

struct Oracle<'a> {
    set: &'a OverloadSet,
    signatures: Vec<Signature<'a>>,
}

/// Every type the derivations give, once.
fn types_distinct<'a>(derivations: &[Derivation<'a>]) -> Vec<Type<'a>> {
    let mut types = Vec::new();
    for result in derivations.iter().filter_map(|derivation| derivation.result) {
        if !types.contains(&result) {
            types.push(result);
        }
    }
    types
}

/// Every way to take one element of each list, in order.
fn combinations<'list, 'a>(lists: &'list [Vec<Derivation<'a>>]) -> Vec<Vec<&'list Derivation<'a>>> {
    lists.iter().fold(vec![Vec::new()], |prefixes, list| {
        let longer = |prefix: Vec<&'list Derivation<'a>>| {
            list.iter().map(move |derivation| [prefix.as_slice(), &[derivation]].concat())
        };
        prefixes.into_iter().flat_map(longer).collect()
    })
}

fn ascending(mut candidates: Vec<u32>) -> Vec<u32> {
    candidates.sort_unstable();
    candidates.dedup();
    candidates
}

/// The positions in evaluation order at which the derivations do not all take one candidate.
fn positions_differing(derivations: &[Derivation]) -> Vec<usize> {
    let first = &derivations[0].choices;
    let differs = |position: &usize| derivations.iter().any(|other| other.choices[*position] != first[*position]);
    (0..first.len()).filter(differs).collect()
}

/// R-282: "the error naming the candidates of every node where the derivations differ".
fn candidates_differing(derivations: &[Derivation]) -> Vec<u32> {
    let positions = positions_differing(derivations);
    let at_positions = |derivation: &Derivation| -> Vec<u32> {
        positions.iter().map(|&position| derivation.choices[position].candidate).collect()
    };
    ascending(derivations.iter().flat_map(at_positions).collect())
}

impl<'a> Oracle<'a> {
    fn new(set: &'a OverloadSet) -> Oracle<'a> {
        Oracle { set, signatures: set.candidates.iter().map(Signature::from_candidate).collect() }
    }

    fn node_read(&self, node: u32) -> &'a OverloadNode {
        &self.set.nodes[node as usize]
    }

    fn signature(&self, choice: Choice) -> &Signature<'a> {
        &self.signatures[choice.candidate as usize]
    }

    /// The candidates of a use whose arguments give the types of `lists`, R-185, R-186, R-192.
    fn candidates(&self, written: Use, lists: &[Vec<Derivation<'a>>]) -> Vec<Brought> {
        let types: Vec<Vec<Type>> = lists.iter().map(|list| types_distinct(list)).collect();
        let brings = |operands: &[Vec<Type>], owner: Base| operands.iter().flatten().any(|known| known.base == owner);
        // Whether the use meets the candidate, and if so whether through a literal alone.
        let meets = |signature: &Signature| match written {
            Use::Name(name) => (signature.name == name).then_some(false),
            Use::Receiver(symbol) => {
                let receiver = types.first().expect("a call through a receiver has the receiver as its first argument");
                let owned = signature.owner.is_some_and(|owner| receiver.iter().any(|known| known.base == owner));
                (signature.symbol == symbol && !signature.is_associated() && owned).then_some(false)
            }
            Use::Operator(symbol) => {
                // R-192: "An untyped literal brings the operators attached to the built-in types of its class".
                let literal = types.iter().any(Vec::is_empty);
                let known = types.iter().any(|types| !types.is_empty());
                match signature.owner {
                    _ if signature.symbol != symbol => None,
                    None => Some(false),
                    Some(owner) if brings(&types, owner) => Some(false),
                    Some(owner) => (literal && owner.is_integer()).then_some(known),
                }
            }
        };
        let brought =
            |(candidate, signature)| meets(signature).map(|by_literal_alone| Brought { candidate, by_literal_alone });
        (0..).zip(&self.signatures).filter_map(brought).collect()
    }

    /// Whether the arguments fit the candidate at the tier, and if so whether only by joining.
    fn fits(&self, asked: Asked, signature: &Signature, arguments: &[Argument]) -> Option<bool> {
        let Asked { written, tier } = asked;
        let parameters = &signature.parameters;
        if parameters.len() != arguments.len() {
            return None;
        }
        // R-282: two scalar operands "of two types of which neither widens to the other never widen in the second tier
        // either", "a shift's right operand excepted", and "a shift's left operand always keeps its type". An untyped
        // literal has no known type, so the operand beside it widens.
        let known: Vec<Base> = arguments.iter().filter_map(Argument::known).map(|known| known.base).collect();
        let apart = matches!(written, Use::Operator(_))
            && arguments.len() == 2
            && matches!(known[..], [left, right] if left.is_apart(right));
        let all_pass = |arguments: &[Argument], widening: [bool; 2]| {
            arguments.iter().zip(parameters).enumerate().all(|(position, (argument, parameter))| {
                let passing =
                    Passing { as_receiver: written.passes_as_receiver(position), widening: widening[position.min(1)] };
                argument.fits(*parameter, tier, passing)
            })
        };
        let all_fit =
            |arguments: &[Argument]| all_pass(arguments, if written.is_shift() { [false, true] } else { [!apart; 2] });
        let (Use::Operator(_), &[left, right]) = (written, arguments) else {
            return all_fit(arguments).then_some(false);
        };
        if written.is_shift() {
            // R-116: "An untyped literal right operand takes the left operand's type where that is an integer", and
            // beside any other left operand "it takes its parameter's type".
            let shifted = left.known().map_or(parameters[0].base, |known| known.base);
            if let ArgumentKind::Literal(value) = right.kind
                && shifted.is_integer()
            {
                return (shifted.holds(value) && all_fit(&[left, Argument::held_in_temporary(shifted)]))
                    .then_some(false);
            }
            return all_fit(arguments).then_some(false);
        }
        // R-031: the join is of two operand types "where each is one known type".
        let (Some(left_type), Some(right_type)) = (left.known(), right.known()) else {
            return all_fit(arguments).then_some(false);
        };
        if left.several || right.several {
            return all_fit(arguments).then_some(false);
        }
        if all_fit(arguments) {
            return Some(false);
        }
        if tier == Tier::Exact {
            return None;
        }
        let joined = if left_type.base.widens_to(right_type.base) {
            [Argument::widened(right_type.base), right]
        } else if right_type.base.widens_to(left_type.base) {
            [left, Argument::widened(left_type.base)]
        } else if left_type.base == right_type.base
            && matches!(
                (left_type.pointer, right_type.pointer),
                (Pointer::Write, Pointer::Read) | (Pointer::Read, Pointer::Write)
            )
        {
            // R-283: "an operator's `*mut T` and `*T` operands join as `*T`".
            let reading = ArgumentKind::Known(Type { pointer: Pointer::Read, base: left_type.base });
            [Argument { kind: reading, ..left }, Argument { kind: reading, ..right }]
        } else {
            return None;
        };
        // The operands widened by joining, so nothing is left to widen.
        all_pass(&joined, [false; 2]).then_some(true)
    }

    /// Every derivation of the node, or the candidates the errors in it name: "Every node that no candidate fits though
    /// each of its arguments resolves is an error of its own [...] and a node over one of them says nothing more".
    /// R-282 decides the tier per node, over every choice below it.
    fn derivations(&self, node: u32) -> Result<Vec<Derivation<'a>>, Vec<u32>> {
        let leaf = |result| vec![Derivation { choices: Vec::new(), result, joined: false, converted: false }];
        let (name, children) = match self.node_read(node) {
            OverloadNode::Local { type_text, .. } => return Ok(leaf(Some(Type::parse(type_text)))),
            OverloadNode::Literal { .. } => return Ok(leaf(None)),
            OverloadNode::Call { name, arguments } => (name, arguments),
        };
        let mut lists = Vec::new();
        let mut named = Vec::new();
        let written = Use::from_name(name);
        for (position, &child) in children.iter().enumerate() {
            // R-185, R-261: a receiver has a type before its functions are found, so a literal's is its default.
            if let (0, Use::Receiver(_), OverloadNode::Literal { value }) = (position, written, self.node_read(child)) {
                if DEFAULT_INTEGER.holds(*value) {
                    lists.push(leaf(Some(Type::value(DEFAULT_INTEGER))));
                }
                continue;
            }
            match self.derivations(child) {
                Ok(list) => lists.push(list),
                Err(candidates) => named.extend(candidates),
            }
        }
        if lists.len() < children.len() {
            return Err(named);
        }
        let candidates = self.candidates(written, &lists);
        let several: Vec<bool> = lists.iter().map(|list| types_distinct(list).len() > 1).collect();
        let rows = combinations(&lists);
        for tier in [Tier::Exact, Tier::Joining, Tier::Converting, Tier::Demanding] {
            let mut found = Vec::new();
            for row in &rows {
                let argument = |position: usize| {
                    let (mutable_place, literal) = match self.node_read(children[position]) {
                        OverloadNode::Local { mutable, .. } => (*mutable, None),
                        OverloadNode::Literal { value } => (false, Some(*value)),
                        OverloadNode::Call { .. } => (false, None),
                    };
                    // A literal that has a type here is a receiver.
                    let kind = match (literal, row[position].result) {
                        (Some(value), None) => ArgumentKind::Literal(value),
                        (_, result) => ArgumentKind::Known(result.expect("a local and a call have a type")),
                    };
                    Argument { kind, mutable_place, several: several[position], widened: false }
                };
                let arguments: Vec<Argument> = (0..row.len()).map(argument).collect();
                for &Brought { candidate, by_literal_alone } in &candidates {
                    if by_literal_alone && tier != Tier::Exact {
                        continue;
                    }
                    let signature = &self.signatures[candidate as usize];
                    let Some(joined) = self.fits(Asked { written, tier }, signature, &arguments) else { continue };
                    let mut choices: Vec<Choice> = row.iter().flat_map(|below| below.choices.iter().copied()).collect();
                    choices.push(Choice { node, candidate });
                    found.push(Derivation {
                        choices,
                        result: Some(signature.result),
                        joined: joined || row.iter().any(|below| below.joined),
                        converted: tier == Tier::Converting || row.iter().any(|below| below.converted),
                    });
                }
            }
            if matches!(written, Use::Receiver(_)) {
                self.receivers_pick(&mut found);
            }
            if !found.is_empty() {
                return if tier == Tier::Demanding { Err(Vec::new()) } else { Ok(found) };
            }
        }
        Err(candidates.iter().filter(|one| !one.by_literal_alone).map(|one| one.candidate).collect())
    }

    /// R-282: "Two methods of one name that differ in their receiver's pointer and whose results differ in more than a
    /// pointer's mutability are no such pair, and the receiver's place picks, R-194, the writing one on a `mut` place".
    fn receivers_pick(&self, found: &mut Vec<Derivation<'a>>) {
        let root = |derivation: &Derivation| self.signature(*derivation.choices.last().expect("a call has a choice"));
        let picks = |reading: &Signature, writing: &Signature| {
            let [(read, read_rest), (write, write_rest)] =
                [reading, writing].map(|one| one.parameters.split_first().expect("a method has a receiver"));
            (read.pointer, write.pointer) == (Pointer::Read, Pointer::Write)
                && read.base == write.base
                && read_rest == write_rest
                && !reading.result.differs_in_mutability_at_most(writing.result)
        };
        let is_kept: Vec<bool> =
            found.iter().map(|one| !found.iter().any(|other| picks(root(one), root(other)))).collect();
        let mut kept = is_kept.into_iter();
        found.retain(|_| kept.next() == Some(true));
    }

    /// The candidates the root takes in the derivations.
    fn root_candidates(derivations: &[Derivation]) -> Vec<u32> {
        ascending(derivations.iter().filter_map(|one| one.choices.last()).map(|root| root.candidate).collect())
    }

    /// R-116: with nothing expected, a shift of an untyped literal that is the whole expression is an error, whatever
    /// fits.
    fn root_shifts_untyped(&self) -> bool {
        let OverloadNode::Call { name, arguments } = self.node_read(self.set.root) else { return false };
        self.set.expected.is_none()
            && Use::from_name(name).is_shift()
            && matches!(self.node_read(arguments[0]), OverloadNode::Literal { .. })
    }

    /// The derivations whose root the statement's place takes, R-282, or the candidates of the root's set.
    fn expected(&self, derivations: Vec<Derivation<'a>>) -> Result<Vec<Derivation<'a>>, Vec<u32>> {
        let Some(expected) = self.set.expected.as_deref().map(Type::parse) else { return Ok(derivations) };
        if let OverloadNode::Literal { value } = self.node_read(self.set.root) {
            return if expected.fits_exactly(Type::value(expected.base)) && expected.base.holds(*value) {
                Ok(derivations)
            } else {
                Err(Vec::new())
            };
        }
        let takes = |derivation: &Derivation| derivation.result.is_some_and(|result| result.fits_exactly(expected));
        if derivations.iter().any(takes) {
            return Ok(derivations.into_iter().filter(takes).collect());
        }
        // "Where the expected type is in no member of a set, the set must hold exactly one type, which converts".
        if let [only] = types_distinct(&derivations)[..]
            && only.converts_to(expected, true)
        {
            return Ok(derivations);
        }
        Err(Self::root_candidates(&derivations))
    }

    /// R-282: whether the derivations give one parameter different results of two overloads. "A parameter both members
    /// of such a pair fit [...] is an error where their results differ".
    fn clash_at_parameter(&self, one: &Derivation, other: &Derivation) -> bool {
        let pairs = || one.choices.iter().zip(&other.choices);
        let takes = |parent: &Choice, node: u32| match self.node_read(parent.node) {
            OverloadNode::Call { arguments, .. } => arguments.contains(&node),
            OverloadNode::Local { .. } | OverloadNode::Literal { .. } => false,
        };
        pairs().any(|(&below, &below_other)| {
            self.signature(below).result != self.signature(below_other).result
                && pairs().any(|(parent, parent_other)| parent == parent_other && takes(parent, below.node))
        })
    }

    /// R-282: of overloads that differ only in pointer mutability the reading one, where both are left and no parameter
    /// takes a different result from each. Those stay, told apart by a `let mut` local, so that no literal defaults.
    fn reading(&self, derivations: Vec<Derivation<'a>>) -> Vec<Derivation<'a>> {
        let reads = |reading: &Derivation, writing: &Derivation| {
            reading.choices != writing.choices
                && !self.clash_at_parameter(reading, writing)
                && reading.choices.iter().zip(&writing.choices).all(|(&reading, &writing)| {
                    reading == writing || self.signature(reading).reads_where_writes(self.signature(writing))
                })
        };
        let kept = |writing: &&Derivation| !derivations.iter().any(|reading| reads(reading, writing));
        derivations.iter().filter(kept).cloned().collect()
    }

    /// R-116: whether the literal at the position of a shift's count takes its type from an integer left operand, so
    /// that it neither tells candidates apart nor defaults.
    fn follows_shifted(&self, derivation: &Derivation, position: usize, index: usize) -> bool {
        let choice = derivation.choices[position];
        let OverloadNode::Call { name, arguments } = self.node_read(choice.node) else { return false };
        if !Use::from_name(name).is_shift() || index == 0 {
            return false;
        }
        let shifted = match self.node_read(arguments[0]) {
            OverloadNode::Local { type_text, .. } => Type::parse(type_text),
            OverloadNode::Literal { .. } => self.signature(choice).parameters[0],
            OverloadNode::Call { .. } => {
                let below = derivation.choices.iter().find(|below| below.node == arguments[0]);
                self.signature(*below.expect("a call below a choice is chosen too")).result
            }
        };
        shifted.base.is_integer()
    }

    /// R-261, R-282: the derivations left once the literals that tell them apart took their default, together over the
    /// whole expression, or `None` where an argument of a known type tells candidates apart.
    fn defaulted(&self, derivations: &[Derivation<'a>]) -> Option<Vec<Derivation<'a>>> {
        let mut defaulting: Vec<(usize, usize)> = Vec::new();
        for position in positions_differing(derivations) {
            let OverloadNode::Call { name, arguments } = self.node_read(derivations[0].choices[position].node) else {
                unreachable!("a choice is made at a call node")
            };
            for (index, &argument) in arguments.iter().enumerate() {
                let parameter = |one: &Derivation| self.signature(one.choices[position]).parameters[index];
                if derivations.iter().all(|one| parameter(one) == parameter(&derivations[0])) {
                    continue;
                }
                match self.node_read(argument) {
                    OverloadNode::Local { .. } => return None,
                    OverloadNode::Literal { .. } if index == 0 && matches!(Use::from_name(name), Use::Receiver(_)) => {
                        return None;
                    }
                    OverloadNode::Literal { .. } => defaulting.push((position, index)),
                    // "an argument that is itself such a call or operator counts through its own arguments": its own
                    // position is among the differing ones. A call of one type is an argument of a known type.
                    OverloadNode::Call { .. } => {
                        let choices = &derivations[0].choices;
                        let below = choices.iter().position(|choice| choice.node == argument);
                        let below = below.expect("a call below a choice is chosen too");
                        let result = |one: &Derivation| self.signature(one.choices[below]).result;
                        if derivations.iter().all(|one| result(one) == result(&derivations[0])) {
                            return None;
                        }
                    }
                }
            }
        }
        let takes_defaults = |one: &&Derivation| {
            defaulting.iter().all(|&(position, index)| {
                self.follows_shifted(one, position, index)
                    || self.signature(one.choices[position]).parameters[index].base == DEFAULT_INTEGER
            })
        };
        Some(derivations.iter().filter(takes_defaults).cloned().collect())
    }

    fn answer(&self) -> Result<Derivation<'a>, Vec<u32>> {
        let derivations = self.derivations(self.set.root).map_err(ascending)?;
        if self.root_shifts_untyped() {
            return Err(Self::root_candidates(&derivations));
        }
        let mut left = self.reading(self.expected(derivations)?);
        if left.len() > 1
            && let Some(defaulted) = self.defaulted(&left)
            && !defaulted.is_empty()
        {
            left = defaulted;
        }
        if left.len() > 1 { Err(candidates_differing(&left)) } else { Ok(left.remove(0)) }
    }
}

/// Resolves the statement by enumerating every derivation of it.
pub fn overload_judge(set: &OverloadSet) -> Judged {
    let Derivation { choices, joined, converted, .. } = match Oracle::new(set).answer() {
        Ok(derivation) => derivation,
        Err(candidates) => {
            let resolution = Resolution::Error { candidates };
            return Judged { resolution, joined: false, converted: false, literal: false };
        }
    };
    let is_literal = |node: &u32| matches!(set.nodes[*node as usize], OverloadNode::Literal { .. });
    let takes_literal = |choice: &Choice| match &set.nodes[choice.node as usize] {
        OverloadNode::Call { arguments, .. } => arguments.iter().any(is_literal),
        OverloadNode::Local { .. } | OverloadNode::Literal { .. } => false,
    };
    let literal = choices.iter().any(takes_literal);
    let resolution = Resolution::Unique(choices.into_iter().map(|choice| choice.candidate).collect());
    Judged { resolution, joined, converted, literal }
}

/// The answer alone, of `overload_judge`.
pub fn overload_resolve(set: &OverloadSet) -> Resolution {
    overload_judge(set).resolution
}

/// A type's text, a struct with `scope` before it.
fn type_text(shown: Type, scope: &str) -> String {
    let pointer = match shown.pointer {
        Pointer::None => "",
        Pointer::Read => "*",
        Pointer::Write => "*mut ",
    };
    match shown.base {
        Base::Integer { signed, bits } => format!("{pointer}{}{bits}", if signed { 's' } else { 'u' }),
        Base::Boolean => format!("{pointer}b8"),
        Base::Struct(name) => format!("{pointer}{scope}{name}"),
    }
}

const PARAMETER_NAMES: [&str; 4] = ["first", "second", "third", "fourth"];

fn candidate_of(index: usize, declared: &Declaration) -> Candidate {
    let (name, parameters, result) = (declared.name(), &declared.parameters, declared.result);
    let named = |scope: &str| -> Vec<(String, String)> {
        let pairs = PARAMETER_NAMES.iter().zip(parameters);
        pairs.map(|(parameter, shown)| (parameter.to_string(), type_text(*shown, scope))).collect()
    };
    let shown: Vec<String> = named("main.").iter().map(|(name, shown)| format!("{name}: {shown}")).collect();
    Candidate {
        label: format!("candidate {index}"),
        name: name.clone(),
        parameters: named(""),
        result: type_text(result, ""),
        display: format!("main.{name}: fn({}) -> {}", shown.join(", "), type_text(result, "main.")),
    }
}

/// The expression as the program writes it: an operator in parentheses, R-257 leaving no fixity to decide.
fn expression_text(set: &OverloadSet, node: u32) -> String {
    let (name, arguments) = match &set.nodes[node as usize] {
        OverloadNode::Local { name, .. } => return name.clone(),
        OverloadNode::Literal { value } => return value.to_string(),
        OverloadNode::Call { name, arguments } => (name, arguments),
    };
    let mut written: Vec<String> = arguments.iter().map(|&argument| expression_text(set, argument)).collect();
    match Use::from_name(name) {
        Use::Name(name) => format!("{name}({})", written.join(", ")),
        Use::Receiver(symbol) => {
            let receiver = written.remove(0);
            let literal = matches!(set.nodes[arguments[0] as usize], OverloadNode::Literal { .. });
            let receiver = if literal { format!("({receiver})") } else { receiver };
            format!("{receiver}.{symbol}({})", written.join(", "))
        }
        Use::Operator(symbol) => {
            let mut operands = written.into_iter();
            let mut text = String::new();
            for character in symbol.chars() {
                match character {
                    '_' => text.push_str(&operands.next().expect("an operator has one operand per underscore")),
                    _ => text.push(character),
                }
            }
            text
        }
    }
}

/// The lines a value of the type needs before it, and the value. A pointer's target is a local named `target`.
fn value_text(wanted: Type, target: &str) -> (Option<String>, String) {
    let value = match wanted.base {
        Base::Integer { .. } => "1",
        Base::Boolean => "true",
        Base::Struct(_) => ".{ cents = 1 }",
    };
    let base = type_text(Type::value(wanted.base), "");
    match wanted.pointer {
        Pointer::None => (None, value.to_string()),
        Pointer::Read => (Some(format!("let {target}: {base} = {value};")), format!("&{target}")),
        Pointer::Write => (Some(format!("let mut {target}: {base} = {value};")), format!("&mut {target}")),
    }
}

/// The case's program and the 1-based line of its statement.
pub(crate) fn program_text(set: &OverloadSet) -> (String, u32) {
    let mut lines: Vec<String> = ["scope main;", "", "const io := scope \"std/io\";", ""].map(String::from).to_vec();
    lines.extend(["const Price := struct {", "    cents: u32;", "};", ""].map(String::from));
    for candidate in &set.candidates {
        let named: Vec<String> = candidate.parameters.iter().map(|(name, shown)| format!("{name}: {shown}")).collect();
        // One symbol has one group in the whole program, a shift the one of `language/core`'s table, R-269, and a form
        // of words none.
        let mark = match Signature::from_candidate(candidate).symbol {
            symbol if Use::from_name(symbol).is_shift() => "@precedence(.shift) ",
            symbol if symbol.starts_with("(_") => "@precedence(.add) ",
            _ => "",
        };
        let (name, result) = (&candidate.name, &candidate.result);
        lines.push(format!("{mark}const {name} := fn({}) -> {result} {{", named.join(", ")));
        lines.push(format!("    io.print_line(\"{}\");", candidate.label));
        let (target, value) = value_text(Type::parse(result), "target");
        lines.extend(target.map(|line| format!("    {line}")));
        lines.push(format!("    return {value};"));
        lines.extend(["};", ""].map(String::from));
    }
    lines.push("const main := fn() {".to_string());
    let mut declared = BTreeSet::new();
    for node in &set.nodes {
        let OverloadNode::Local { name, type_text, mutable } = node else { continue };
        if !declared.insert(name) {
            continue;
        }
        let (target, value) = value_text(Type::parse(type_text), &format!("{name}_target"));
        lines.extend(target.map(|line| format!("    {line}")));
        lines.push(format!("    let {}{name}: {type_text} = {value};", if *mutable { "mut " } else { "" }));
    }
    let expression = expression_text(set, set.root);
    lines.push(match &set.expected {
        Some(expected) => format!("    let chosen: {expected} = {expression};"),
        None => format!("    let chosen := {expression};"),
    });
    let statement_line = u32::try_from(lines.len()).expect("a case has a few dozen lines");
    lines.push("};".to_string());
    (lines.join("\n") + "\n", statement_line)
}

/// A declaration while a case is drawn.
#[derive(Clone, PartialEq)]
struct Declaration {
    owner: Option<Base<'static>>,
    symbol: &'static str,
    parameters: Vec<Type<'static>>,
    result: Type<'static>,
}

impl Declaration {
    fn name(&self) -> String {
        match self.owner {
            Some(owner) => format!("{}.{}", type_text(Type::value(owner), ""), self.symbol),
            None => self.symbol.to_string(),
        }
    }

    fn is_operator(&self) -> bool {
        self.symbol.starts_with('(')
    }
}

const PRICE: Base<'static> = Base::Struct("Price");
const NODE_COUNT_MAX: usize = 8;
const LOCAL_NAMES: [&str; NODE_COUNT_MAX] = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
/// The widths a literal's largest values are drawn at: the most an integer of so many bits holds, or one more.
const LIMIT_BITS: [u32; 8] = [7, 8, 15, 16, 31, 32, 63, 64];

/// Where an argument is drawn: the parameter it goes to, the use that is written, its position and depth, and whether an
/// untyped literal may stand there.
struct ArgumentAt<'a> {
    parameter: Type<'static>,
    written: Use<'a>,
    position: usize,
    depth: usize,
    untyped: bool,
}

/// The case being drawn; `remaining` counts the nodes still free beside those the calls above reserved for their
/// arguments.
struct Generator {
    random: Random,
    declarations: Vec<Declaration>,
    nodes: Vec<OverloadNode>,
    remaining: usize,
}

impl Generator {
    fn percent(&mut self, percent: u64) -> bool {
        self.random.below(100) < percent
    }

    fn index(&mut self, count: usize) -> usize {
        usize::try_from(self.random.below(count as u64)).expect("a draw below a usize is one")
    }

    fn integer(&mut self) -> Base<'static> {
        let bits = [8, 16, 32, 32, 32, 64, 64, 64, 64, 128][self.index(10)];
        Base::Integer { signed: self.percent(50), bits }
    }

    fn base(&mut self) -> Base<'static> {
        match self.random.below(100) {
            0..27 => PRICE,
            27..31 => Base::Boolean,
            _ => self.integer(),
        }
    }

    fn pointer(&mut self, read: u64, write: u64) -> Pointer {
        match self.random.below(100) {
            draw if draw < read => Pointer::Read,
            draw if draw < read + write => Pointer::Write,
            _ => Pointer::None,
        }
    }

    fn draw_type(&mut self, read: u64, write: u64) -> Type<'static> {
        Type { pointer: self.pointer(read, write), base: self.base() }
    }

    /// Adds the declaration unless its name has one of the same parameters: overloads that differ only in their
    /// result are not drawn.
    fn declare(&mut self, declared: Declaration) {
        let same = |other: &Declaration| {
            (other.owner, other.symbol, &other.parameters) == (declared.owner, declared.symbol, &declared.parameters)
        };
        if !self.declarations.iter().any(same) {
            self.declarations.push(declared);
        }
    }

    /// A shift, R-116: mostly attached to an unsigned integer as `std` attaches its own, sometimes to a struct, its
    /// count an unsigned integer of any width.
    fn shift(&mut self, wanted: Type<'static>) -> Declaration {
        let unsigned = |base| match base {
            Base::Integer { bits, .. } => Base::Integer { signed: false, bits },
            Base::Boolean | Base::Struct(_) => base,
        };
        let shifted = match self.random.below(100) {
            0..25 => PRICE,
            25..35 => self.integer(),
            35..65 if wanted.base.is_integer() => wanted.base,
            _ => unsigned(self.integer()),
        };
        let count = if shifted.is_integer() && self.percent(45) { shifted } else { self.integer() };
        let parameters = vec![
            Type { pointer: self.pointer(8, 5), base: shifted },
            Type { pointer: self.pointer(4, 2), base: unsigned(count) },
        ];
        let owner = if self.percent(82) { Some(shifted) } else { None };
        Declaration { owner, symbol: ["(_ << _)", "(_ >> _)"][self.index(2)], parameters, result: wanted }
    }

    /// The declaration a call is built around: arguments are drawn to fit it.
    fn primary(&mut self, wanted: Type<'static>) -> Declaration {
        if self.remaining >= 2 && self.percent(14) {
            return self.shift(wanted);
        }
        let shape = self.random.below(100);
        if shape < 40 && self.remaining >= 2 {
            let symbol = ["(_ <+> _)", "(_ <+> _)", "(_ <*> _)"][self.index(3)];
            let owner = self.base();
            let own = Type { pointer: self.pointer(20, 14), base: owner };
            let other = match self.random.below(100) {
                0..55 => Type { pointer: self.pointer(15, 5), base: owner },
                _ if owner.is_scalar() && self.percent(70) => Type { pointer: self.pointer(10, 5), base: PRICE },
                _ => self.draw_type(10, 5),
            };
            let parameters = if self.percent(70) { vec![own, other] } else { vec![other, own] };
            let owner = if self.percent(68) { Some(owner) } else { None };
            return Declaration { owner, symbol, parameters, result: wanted };
        }
        if shape < 68 {
            let owner = if self.percent(60) { PRICE } else { self.integer() };
            let mut parameters = vec![Type { pointer: self.pointer(35, 25), base: owner }];
            if self.remaining >= 2 && self.percent(45) {
                parameters.push(self.draw_type(10, 5));
            }
            let symbol = ["scale", "measure"][self.index(2)];
            return Declaration { owner: Some(owner), symbol, parameters, result: wanted };
        }
        let count = 1 + self.index(self.remaining.min(3));
        let parameters = (0..count).map(|_| self.draw_type(14, 10)).collect();
        Declaration { owner: None, symbol: ["pick", "weigh", "blend"][self.index(3)], parameters, result: wanted }
    }

    /// Another declaration of the use of `primary`, near enough to compete with it.
    fn competitor(&mut self, primary: &Declaration) -> Declaration {
        let mut other = primary.clone();
        let position = self.index(other.parameters.len());
        let pointers: Vec<usize> =
            (0..other.parameters.len()).filter(|&index| other.parameters[index].pointer != Pointer::None).collect();
        let flip = |shown: &mut Type| {
            shown.pointer = match shown.pointer {
                Pointer::None => Pointer::None,
                Pointer::Read => Pointer::Write,
                Pointer::Write => Pointer::Read,
            }
        };
        let kind = self.random.below(100);
        if kind < 40 && !pointers.is_empty() {
            // A pair that differs only in pointer mutability, R-282, its results equal or differing the same way.
            let flipped = pointers[self.index(pointers.len())];
            flip(&mut other.parameters[flipped]);
            if self.percent(70) {
                flip(&mut other.result);
            }
            return other;
        }
        if self.percent(50) {
            other.result = self.draw_type(12, 8);
        }
        match kind {
            40..46 => {
                other.parameters[position].pointer = self.pointer(40, 30);
            }
            46..60 if !primary.is_operator() => {
                if other.parameters.len() > 1 && self.percent(50) {
                    other.parameters.pop();
                } else {
                    other.parameters.push(self.draw_type(14, 10));
                }
            }
            46..54 => {
                other.owner = if other.owner.is_some() { None } else { Some(other.parameters[0].base) };
            }
            60..70 if !primary.is_operator() && primary.owner.is_some() => {
                // An associated function, R-185, which a use through a receiver does not find.
                other.parameters[0] = Type::value(self.integer());
            }
            _ if other.owner.is_some_and(Base::is_integer) && self.percent(75) => {
                // The same function attached to another integer type, as `std` attaches its operators.
                let (from, to) = (other.owner, self.integer());
                other.owner = Some(to);
                for parameter in other.parameters.iter_mut().filter(|parameter| Some(parameter.base) == from) {
                    parameter.base = to;
                }
            }
            _ => {
                let owned = other.owner == Some(other.parameters[position].base);
                if owned && other.parameters.len() > 1 {
                    let changed = (position + 1) % other.parameters.len();
                    other.parameters[changed].base = self.base();
                } else if !owned {
                    let was_integer = other.parameters[position].base.is_integer();
                    let changed = if was_integer && self.percent(75) { self.integer() } else { self.base() };
                    other.parameters[position].base = changed;
                }
            }
        }
        other
    }

    fn call(&mut self, wanted: Type<'static>, depth: usize) -> u32 {
        let mut primary = self.primary(wanted);
        self.remaining -= primary.parameters.len();
        let only_associated = primary.owner.is_some() && !primary.is_operator() && self.percent(6);
        let receiver = primary.parameters[0];
        if only_associated {
            primary.parameters[0] = Type::value(self.integer());
        }
        self.declare(primary.clone());
        for _ in 0..self.random.below(4) {
            let other = self.competitor(&primary);
            self.declare(other);
        }
        if only_associated {
            primary.parameters[0] = receiver;
        }
        let written = match primary.owner {
            _ if primary.is_operator() => Use::Operator(primary.symbol),
            Some(_) => Use::Receiver(primary.symbol),
            None => Use::Name(primary.symbol),
        };
        let mut arguments = Vec::new();
        // Two errors that stand apart, R-142.
        let apart = depth == 0 && primary.parameters.len() > 1 && self.remaining > 1 && self.percent(10);
        for (position, &parameter) in primary.parameters.iter().enumerate() {
            if apart && position < 2 {
                arguments.push(self.failing_call(parameter));
                continue;
            }
            // An operator of the language over literals alone folds, R-261, and calls no shift.
            let folds = written.is_shift()
                && arguments
                    .first()
                    .is_some_and(|&left: &u32| matches!(self.nodes[left as usize], OverloadNode::Literal { .. }));
            let argument =
                self.argument(ArgumentAt { parameter, written, position, depth: depth + 1, untyped: !folds });
            arguments.push(argument);
        }
        let name = if let Use::Receiver(symbol) = written { format!(".{symbol}") } else { primary.symbol.to_string() };
        self.push(OverloadNode::Call { name, arguments })
    }

    fn push(&mut self, node: OverloadNode) -> u32 {
        self.nodes.push(node);
        u32::try_from(self.nodes.len() - 1).expect("a case has at most eight nodes")
    }

    /// A call that its own declaration does not fit, by the type of its argument or, sometimes, for want of a `*mut`.
    fn failing_call(&mut self, result: Type<'static>) -> u32 {
        self.remaining -= 1;
        if self.percent(20) {
            let (owner, symbol) = (Some(PRICE), ["scale", "measure"][self.index(2)]);
            let parameters = vec![Type { pointer: Pointer::Write, base: PRICE }];
            self.declare(Declaration { owner, symbol, parameters, result });
            let receiver = self.local_of(Type::value(PRICE), false);
            return self.push(OverloadNode::Call { name: format!(".{symbol}"), arguments: vec![receiver] });
        }
        let symbol = ["pick", "weigh", "blend"][self.index(3)];
        let parameter = self.draw_type(14, 10);
        self.declare(Declaration { owner: None, symbol, parameters: vec![parameter], result });
        let given = loop {
            let given = self.draw_type(10, 10);
            if !given.fits_exactly(parameter) && !given.converts_to(parameter, true) {
                break given;
            }
        };
        let argument = self.local_of(given, false);
        self.push(OverloadNode::Call { name: symbol.to_string(), arguments: vec![argument] })
    }

    /// A call of a reading and a writing overload whose results a parameter over `base` reads alike, an error where
    /// both fit, R-282.
    fn pair_call(&mut self, base: Base<'static>) -> u32 {
        self.remaining -= 1;
        let owner = if self.percent(60) { PRICE } else { self.integer() };
        let symbol = ["scale", "measure"][self.index(2)];
        for pointer in [Pointer::Read, Pointer::Write] {
            let (parameters, result) = (vec![Type { pointer, base: owner }], Type { pointer, base });
            self.declare(Declaration { owner: Some(owner), symbol, parameters, result });
        }
        let receiver = self.local(Type { pointer: Pointer::Write, base: owner }, true, false);
        self.push(OverloadNode::Call { name: format!(".{symbol}"), arguments: vec![receiver] })
    }

    /// An argument that mostly fits the parameter: a call, an untyped literal where `untyped` allows one, or a local.
    fn argument(&mut self, at: ArgumentAt) -> u32 {
        let ArgumentAt { parameter, written, position, depth, untyped } = at;
        let as_receiver = written.passes_as_receiver(position);
        if self.remaining > 0 && self.percent(if depth == 1 { 60 } else { 50 }) {
            if parameter.pointer == Pointer::None && self.percent(12) {
                return self.pair_call(parameter.base);
            }
            let by_value = as_receiver && parameter.pointer == Pointer::Read && self.percent(50);
            return self.call(if by_value { Type::value(parameter.base) } else { parameter }, depth);
        }
        let literal = parameter.pointer == Pointer::None || as_receiver && parameter.pointer == Pointer::Read;
        if untyped && literal && parameter.base.is_integer() && self.percent(42) {
            let value = if self.percent(if written.is_shift() { 50 } else { 70 }) {
                self.random.below(100)
            } else {
                (u64::MAX >> (64 - LIMIT_BITS[self.index(8)])).saturating_add(self.random.below(2))
            };
            return self.push(OverloadNode::Literal { value });
        }
        self.local(parameter, as_receiver, matches!(written, Use::Operator(_)))
    }

    /// A local that mostly fits the parameter, through every way one passes.
    fn local(&mut self, parameter: Type<'static>, as_receiver: bool, operand: bool) -> u32 {
        let base = parameter.base;
        let mut mutable = self.percent(35);
        let shown = match (parameter.pointer, as_receiver) {
            (Pointer::None, _) => match self.random.below(100) {
                0..10 => Type { pointer: self.pointer(50, 50), base },
                10..15 => self.draw_type(10, 10),
                15..70 if operand || self.percent(25) => {
                    let narrower = self.integer();
                    Type::value(if narrower.widens_to(base) { narrower } else { base })
                }
                _ => parameter,
            },
            (Pointer::Read, true) => Type { pointer: self.pointer(25, 15), base },
            (Pointer::Read, false) => Type { pointer: self.pointer(80, 17), base },
            (Pointer::Write, true) => {
                mutable = self.percent(85);
                Type { pointer: self.pointer(5, 30), base }
            }
            (Pointer::Write, false) => Type { pointer: self.pointer(10, 87), base },
        };
        self.local_of(shown, mutable && shown.pointer == Pointer::None)
    }

    /// A local of the type, one declared before where the draw takes it.
    fn local_of(&mut self, shown: Type<'static>, mutable: bool) -> u32 {
        let text = type_text(shown, "");
        let mut names = BTreeSet::new();
        for node in &self.nodes {
            if let OverloadNode::Local { name, type_text, mutable: other } = node {
                if *type_text == text && *other == mutable && self.random.below(2) == 0 {
                    let again = node.clone();
                    return self.push(again);
                }
                names.insert(name.clone());
            }
        }
        let name = LOCAL_NAMES[names.len()].to_string();
        self.push(OverloadNode::Local { name, type_text: text, mutable })
    }

    fn expected(&mut self, wanted: Type<'static>) -> Option<Type<'static>> {
        match self.random.below(100) {
            0..42 => None,
            42..80 => Some(wanted),
            80..90 => {
                let wider = self.integer();
                Some(Type::value(if wanted.base.widens_to(wider) { wider } else { wanted.base }))
            }
            _ => Some(self.draw_type(12, 12)),
        }
    }
}

/// A case of up to eight nodes, drawn so that arguments mostly fit, and its program.
pub fn overload_generate(seed: Seed) -> OverloadCase {
    let mut generator = Generator {
        random: Random::from_seed(seed),
        declarations: Vec::new(),
        nodes: Vec::new(),
        remaining: NODE_COUNT_MAX - 1,
    };
    let wanted = generator.draw_type(14, 12);
    let root = generator.call(wanted, 0);
    let expected = generator.expected(wanted).map(|expected| type_text(expected, ""));
    for last in (1..generator.declarations.len()).rev() {
        let other = generator.index(last + 1);
        generator.declarations.swap(last, other);
    }
    let candidates = generator.declarations.iter().enumerate();
    let candidates = candidates.map(|(index, one)| candidate_of(index, one)).collect();
    let set = OverloadSet { candidates, nodes: generator.nodes, root, expected };
    let (source, statement_line) = program_text(&set);
    OverloadCase { set, source, statement_line }
}
