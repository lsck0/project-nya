//! The oracle of `engine/oracle/`, R-191, from P3, PROJECT_SPEC, How a module moves: for each ported file
//! `engine/oracle/pins.nc` pins, the commit of the C nyangine it was ported from, built in a worktree of the C
//! repository by the clang linked in the `nya` executable the run names, with `-ffp-contract=off`, R-013, beside the
//! file's probe in nya; each seed's outputs compare as typed values and bit patterns, through the interpreter first
//! and the LLVM build after it. A moved C head never changes a result, since only the pinned commit builds.
//!
//! And the oracles outside the checker that P6's harness runs, R-346, each with the generator of its cases: the
//! brute-force exhaustiveness enumerator over generated switches, generic ones included, R-046; P2's brute-force
//! overload resolver, the `overload` fuzz target's oracle, over generated sets that from P6 overload by return type
//! too, R-186, R-282; and the equal-pair model over `std`'s equatable and hashable types, R-226, R-237, R-239, R-030.
//! None reads the checker: each computes its answer from its own model of the case, which the generator renders into
//! a complete program for the checker to judge.

use std::path::{Path, PathBuf};

use harness::not_supported;
use harness::sim::{Platform, Seed};

use crate::executors::Executor;

/// Where one oracle run reads and writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OracleOptions<'a> {
    /// The `nya` executable whose linked clang builds each C twin and which builds each probe.
    pub nya: &'a Path,
    /// The C nyangine's repository, whose pinned commits are built in worktrees.
    pub nyangine_repository: &'a Path,
    /// `engine/oracle/pins.nc`: each ported file and the C commit it was ported from.
    pub pins_path: &'a Path,
    /// Where the worktrees, the C twins and the probes' builds go.
    pub work_directory: &'a Path,
}

/// One executor's comparison of a probe with its C twin.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExecutorReport {
    pub executor: Executor,
    /// The seeds whose typed outputs differed from the C twin's, ascending; empty when every seed agreed.
    pub seeds_disagreeing: Vec<u64>,
}

/// One probe's run: the ported file, the commit it compared against and what each executor gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProbeReport {
    /// The ported C file, relative to the C repository's root.
    pub file: String,
    /// The full commit the C twin was built from, the one `pins.nc` pins.
    pub commit: String,
    /// The executable whose linked clang built the C twin, `options.nya`.
    pub compiler: PathBuf,
    /// The clang command line the C twin was built with, one argument per element, the compiler's name first.
    pub compile_arguments: Vec<String>,
    /// The first line of the `--version` text of the clang that built the C twin.
    pub clang_version: String,
    /// The seeds compared.
    pub seeds: u64,
    /// The executors in the order they ran.
    pub executors: Vec<ExecutorReport>,
}

/// Runs every probe `options.pins_path` pins against its C twin; a report per probe, or why the oracle did not run.
pub fn oracle_run(_platform: &Platform, _options: &OracleOptions) -> Result<Vec<ProbeReport>, String> {
    Err("not supported yet: P3".to_owned())
}

// ----------------------------------------------------------------------------------------------------- exhaustiveness

/// A type in a switch's model, by its index in `Switch::types`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SwitchTypeId(pub u32);

/// A pattern in a switch's model, by its index in `Switch::patterns`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PatternId(pub u32);

/// A type a scrutinee or a payload has. A scrutinee is a `b8`, a closed enum or a union, which the arms cover value by
/// value, or an open enum, a `u8`, a `char` or a `String`, whose switch ends in its one required `case _`, R-046;
/// tuples and structs stand as payloads.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SwitchType {
    Bool,
    /// A closed enum, its values in declaration order.
    Enum {
        name: String,
        values: Vec<String>,
    },
    /// An `enum open <backing>`, R-037, its named values in declaration order, numbered from 0: it also holds every
    /// value of `backing` it does not name.
    OpenEnum {
        name: String,
        backing: String,
        values: Vec<String>,
    },
    /// The integer `u8`, small enough that the enumerator walks every value.
    U8,
    /// A `char`, a Unicode scalar value.
    Char,
    /// A `String`, matched by its bytes, R-111.
    String,
    /// A nominal union, its variants in declaration order, a generic one's payloads over `Parameter`.
    Union {
        name: String,
        variants: Vec<Variant>,
    },
    /// A tuple of two or more parts, R-213.
    Tuple(Vec<SwitchTypeId>),
    /// A struct, `None` for an anonymous `struct { ... }` written as a payload, its fields in declaration order.
    Struct {
        name: Option<String>,
        fields: Vec<(String, SwitchTypeId)>,
    },
    /// A generic body's type parameter: inhabited and opaque at the definition, so only `_` or a name matches it.
    Parameter(String),
    /// The empty union, R-060: a payload of it cannot be built and is left out of coverage, R-215.
    Noreturn,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Variant {
    pub name: String,
    /// `None` for a variant without payload, `name;`.
    pub payload: Option<SwitchTypeId>,
}

/// The pattern forms of R-212 over the model's types.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pattern {
    /// `_`.
    Wildcard,
    /// A name that binds.
    Binding(String),
    /// `true` or `false`.
    Bool(bool),
    /// An integer literal, `7`.
    Integer(u64),
    /// A character literal, `'q'`.
    Char(char),
    /// A string literal, `"north"`, matched by its bytes.
    String(String),
    /// `start..end`, or `start..=end` when `inclusive`, over integers.
    IntegerRange { start: u64, end: u64, inclusive: bool },
    /// `'a'..'z'`, or `'a'..='z'` when `inclusive`, over characters.
    CharRange { start: char, end: char, inclusive: bool },
    /// `.name`: an enum value, closed or open, or a union variant whatever its payload.
    Name(String),
    /// `.name(pattern)`.
    Variant { name: String, payload: PatternId },
    /// `(pattern, pattern, ...)`.
    Tuple(Vec<PatternId>),
    /// `.{ field = pattern, ... }`, a bare field name being `Binding` of that name; `rest` writes `..`.
    Struct { fields: Vec<(String, PatternId)>, rest: bool },
}

/// One `case`: its alternatives, `case p1, p2`, and whether it has a guard, which the coverage check ignores.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Arm {
    pub alternatives: Vec<PatternId>,
    pub guarded: bool,
}

/// A switch in the enumerator's model: the types and patterns it reaches, flat, the scrutinee's type and the arms in
/// order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Switch {
    pub types: Vec<SwitchType>,
    pub patterns: Vec<Pattern>,
    pub scrutinee: SwitchTypeId,
    pub arms: Vec<Arm>,
}

/// Whether a generated switch's scrutinee is a concrete type or a generic union over a body's `$T`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SwitchShape {
    Concrete,
    Generic,
}

/// A generated switch and the complete program holding it: the declarations, one function whose body returns the
/// switch, its arm `i` giving `i`, and for a generic switch a `main` calling that function at every instance.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GeneratedSwitch {
    pub switch: Switch,
    /// A generic switch's instances, the type each puts for the parameter, `noreturn` among them where the generator
    /// draws it; empty for a concrete switch.
    pub instances: Vec<SwitchType>,
    pub source: String,
    /// The 1-based line of the `switch` keyword.
    pub switch_line: u32,
    /// The 1-based line of each arm's `case`, in arm order.
    pub arm_lines: Vec<u32>,
}

/// The enumerator's verdict on a switch, judged once at the definition, R-046: guards ignored, `noreturn` payloads
/// left out, a type parameter one opaque inhabited value, an open enum's values it does not name one more value, a
/// `char` or a `String` every value a pattern names and one value none names, a `u8` its 256 values.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Coverage {
    /// The first value no arm matches, in R-046's order: `false` before `true`, an enum's values, a union's variants
    /// and a struct's fields in declaration order, a `u8`'s values ascending, a tuple's or a struct's parts
    /// lexicographically with the first part slowest, and of a `char`, a `String` or an open enum the values a pattern
    /// names, ascending by code point or by bytes or in declaration order, then the one value none names. It is written
    /// as R-212 writes patterns, the value none names and a type parameter's value as `_`: `.west`, `.on(true)`,
    /// `.both((false, false))`, `.key(.{ down = true, repeat = false })`, `.byte(1)`, `.text(_)`; `None` when the arms
    /// cover every value, as they always do for an open scrutinee, whose switch ends in `case _`.
    pub missing: Option<String>,
    /// The indices of the arms no value reaches, ascending: an arm is reached when one of its alternatives matches a
    /// value no earlier unguarded arm matches. An open scrutinee's final `case _` is required and never listed, even
    /// where the arms before it cover every value.
    pub unreachable: Vec<u32>,
}

/// A switch of `shape` drawn from `seed`, small enough to stay inside the coverage budget of R-046, its program
/// complete and valid but for the coverage errors the enumerator finds. A concrete switch's scrutinee is any type of
/// `SwitchType` a scrutinee may be, and over an open one the switch ends in exactly one `case _`; a generic one's is a
/// union over the body's `$T`.
pub fn switch_generate(_seed: Seed, _shape: SwitchShape) -> GeneratedSwitch {
    not_supported("P6")
}

/// The brute-force enumerator: every value of the scrutinee's type, tried against the arms in order.
pub fn switch_enumerate(_switch: &Switch) -> Coverage {
    not_supported("P6")
}

// ------------------------------------------------------------------------------------------- return-type overloads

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

/// A node of the expression a statement resolves, by its index in `OverloadSet::nodes`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum OverloadNode {
    /// A call of the overload set `name`, its arguments node indices, left to right.
    Call { name: String, arguments: Vec<u32> },
    /// A local of `main`, declared before the statement with this type's text.
    Local { name: String, type_text: String },
    /// An untyped integer literal, R-261.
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
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverloadCase {
    pub set: OverloadSet,
    pub source: String,
    /// The 1-based line of the statement.
    pub statement_line: u32,
}

/// The brute-force resolver's answer over every assignment of candidates to the call nodes, widening, literal
/// classes, defaults and the per-node conversion tier of R-282 included.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Resolution {
    /// The one derivation: the candidate each call node takes, in evaluation order, arguments left to right before
    /// the call they feed, R-326, which is the order the program prints the candidates' labels.
    Unique(Vec<u32>),
    /// No derivation or several: the candidates the error names, ascending. With none, the candidates of the node
    /// that fits none; with several, the candidates of every node where two derivations differ, R-282, so one root
    /// candidate reached by two choices below it names those choices.
    Error { candidates: Vec<u32> },
}

/// A case drawn from `seed` whose sets overload by return type, R-186: candidates of one name and one parameter list
/// that differ in their result, nested calls among them, statements with and without an expected type, expected
/// types in no member of the root's set, and untyped literal arguments several candidates hold. The `overload` fuzz
/// target draws its sets here, COMPILER_SPEC, Fuzzing. It lands at P2 over parameter types; the return-type sets
/// arrive at P6.
pub fn overload_generate(_seed: Seed) -> OverloadCase {
    not_supported("P2")
}

/// P2's brute-force resolver over `set`, enumerating every assignment of candidates to the call nodes, the `overload`
/// target's oracle, R-346; the result-type sets and the expected type's choice of R-282 arrive at P6.
pub fn overload_resolve(_set: &OverloadSet) -> Resolution {
    not_supported("P2")
}

// -------------------------------------------------------------------------------------------------- equal hashing

/// How a type's `==` and `hash` come about: induced over its parts, R-237, or attached by `std`, R-110, R-226.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Equality {
    Induced,
    Attached,
}

/// A form of type `std` makes `Equatable` and `Hashable`: `struct`, `struct with padding` (a struct whose layout
/// leaves padding bytes between or after its fields), `packed b1 struct` (a struct of `b1` fields packed into one
/// word with unused bits, R-239), `tuple`, `array`, `union`, `enum`, `option` and `result` induced; each integer
/// scalar by its type's name, `u8` to `u128` and `s8` to `s128`, `b1`, `b8`, R-030, `char` and `String` attached; and
/// any other `std` gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HashForm {
    pub name: &'static str,
    pub equality: Equality,
}

/// One pair the program compares: its type's form by index in `hash_forms()`, its type's text, both values as
/// nya expressions, and whether the model holds them equal.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HashPair {
    pub form: u32,
    pub type_text: String,
    pub left: String,
    pub right: String,
    pub equal: bool,
}

/// A generated program over pairs of values: for pair `k` it prints one line, by `==`, `k unequal`, or `k equal`
/// followed by `hash.of(<left>)` and `hash.of(<right>)` in decimal, `hash.of` applied to the pair's two expressions as
/// written, so an equal pair's line shows both hashes: `3 equal 1234 1234`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HashProgram {
    pub pairs: Vec<HashPair>,
    pub source: String,
}

/// Every form the property covers.
pub fn hash_forms() -> Vec<HashForm> {
    not_supported("P6")
}

/// A program drawn from `seed`, its pairs nesting the forms, equal ones built along different paths: two different
/// expressions, so equal padded and packed values reach `==` and `hash` with whatever their unused bytes and bits
/// hold.
pub fn hash_program_generate(_seed: Seed) -> HashProgram {
    not_supported("P6")
}

// ------------------------------------------------------------------------------------------- precedence climbing

/// How two operators of one group beside each other group, R-269.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Associates {
    Left,
    Right,
    None,
}

/// The group graph of a `fold` case: each group's associativity, and the pairs whose first binds tighter, each a
/// relation of the group literal.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GroupGraph {
    pub associativities: Vec<Associates>,
    pub tighter: Vec<[usize; 2]>,
    /// The groups whose entry lost, after an error of its own, a group it stands above, and one it stands below.
    pub lost_below: Vec<usize>,
    pub lost_above: Vec<usize>,
    /// The groups between any two of which nothing is lost.
    pub whole: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChainRole {
    Operand,
    Prefix,
    Infix,
    Postfix,
}

/// What the program says of an operator's group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OperatorGroup {
    /// It joined none, or nothing declares it: tighter than every group.
    Ungrouped,
    Declared(usize),
    /// A group whose entry did not read: tighter and looser than nothing known, itself included.
    Unread,
    /// A failed import or literal may declare it, so nothing about it is known.
    Hidden,
    /// An infix run no scope declares.
    Undeclared,
}

/// A token of a chain: its text, the byte it starts at in the chain, and an operator's group.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ChainToken {
    pub text: &'static str,
    pub start: u32,
    pub role: ChainRole,
    pub group: OperatorGroup,
}
const _: () = assert!(size_of::<ChainToken>() == 40);

/// Why a chain has no tree, at the byte of the operator that shows it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChainError {
    /// A second operator of a group that does not chain.
    NoChain(u32),
    /// Two groups without a path, or a grouped prefix or postfix beside a tighter operator.
    Parentheses(u32),
    /// An infix run no scope declares.
    Undeclared(u32),
    /// Only what a failed import or literal hides, which has its own diagnostic, could say.
    Hidden,
}

/// Which of two operators takes the operand between them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Takes {
    Left,
    Right,
    /// Neither: one group that does not chain.
    NoChain,
    Unrelated,
    Hidden,
}

impl GroupGraph {
    /// Whether a path of relations leads from `from` down to `to`.
    pub fn above(&self, from: usize, to: usize) -> bool {
        self.tighter.iter().any(|&[tighter, looser]| tighter == from && (looser == to || self.above(looser, to)))
    }

    /// Whether a path would lead from `from` down to `to` were each lost group the right one.
    fn may_be_above(&self, from: usize, to: usize) -> bool {
        let mut seen = vec![from];
        let mut position = 0;
        while let Some(&group) = seen.get(position) {
            if self.lost_below.contains(&group) {
                return true;
            }
            let below = self.tighter.iter().filter(|edge| edge[0] == group).map(|edge| edge[1]);
            for next in below.chain(self.lost_above.iter().copied()) {
                if next == to {
                    return true;
                }
                if !seen.contains(&next) {
                    seen.push(next);
                }
            }
            position += 1;
        }
        false
    }

    fn takes(&self, left: OperatorGroup, right: OperatorGroup) -> Takes {
        use OperatorGroup::{Declared, Hidden, Undeclared, Ungrouped, Unread};
        match (left, right) {
            (Hidden | Undeclared, _) | (_, Hidden | Undeclared) => Takes::Hidden,
            // Two ungrouped operators around an operand are a prefix and a postfix, and the postfix binds first.
            (Ungrouped, Ungrouped) => Takes::Right,
            (Ungrouped, _) => Takes::Left,
            (_, Ungrouped) => Takes::Right,
            (Unread, _) | (_, Unread) => Takes::Hidden,
            (Declared(left), Declared(right)) if left == right => match self.associativities[left] {
                Associates::Left => Takes::Left,
                Associates::Right => Takes::Right,
                Associates::None => Takes::NoChain,
            },
            (Declared(left), Declared(right)) if self.above(left, right) => Takes::Left,
            (Declared(left), Declared(right)) if self.above(right, left) => Takes::Right,
            (Declared(left), Declared(right))
                if !(self.whole.contains(&left) && self.whole.contains(&right))
                    && (self.may_be_above(left, right) || self.may_be_above(right, left)) =>
            {
                Takes::Hidden
            }
            _ => Takes::Unrelated,
        }
    }
}

/// The reference of the `fold` target: textbook precedence climbing, one recursive call per operand, asking the graph
/// by search. The tree is written with every pair of parentheses.
pub fn precedence_climb(graph: &GroupGraph, tokens: &[ChainToken]) -> Result<String, ChainError> {
    let mut climber = Climber { graph, tokens, position: 0 };
    climber.expression(None)
}

struct Climber<'case> {
    graph: &'case GroupGraph,
    tokens: &'case [ChainToken],
    position: usize,
}

impl Climber<'_> {
    /// The operand of `outer`, the operator to its left, up to the operator that `outer` binds tighter than.
    fn expression(&mut self, outer: Option<&ChainToken>) -> Result<String, ChainError> {
        let tokens = self.tokens;
        let first = &tokens[self.position];
        self.position += 1;
        let mut tree = first.text.to_owned();
        if first.role == ChainRole::Prefix {
            if let Some(outer) = outer {
                self.prefix_stands(outer, first)?;
            }
            let space = if first.text.starts_with(char::is_alphabetic) { " " } else { "" };
            tree = format!("({}{space}{})", first.text, self.expression(Some(first))?);
        }
        let mut postfix: Option<&ChainToken> = None;
        while let Some(next) = tokens.get(self.position) {
            if next.group == OperatorGroup::Undeclared {
                return Err(ChainError::Undeclared(next.start));
            }
            if let Some(postfix) = postfix.take_if(|_| next.role == ChainRole::Infix) {
                match self.graph.takes(postfix.group, next.group) {
                    Takes::Hidden => return Err(ChainError::Hidden),
                    Takes::Unrelated => return Err(ChainError::Parentheses(next.start)),
                    Takes::NoChain => return Err(ChainError::NoChain(next.start)),
                    Takes::Right if postfix.group != next.group => {
                        return Err(ChainError::Parentheses(postfix.start));
                    }
                    Takes::Left | Takes::Right => {}
                }
            }
            if let Some(outer) = outer {
                match self.graph.takes(outer.group, next.group) {
                    Takes::Hidden => return Err(ChainError::Hidden),
                    Takes::Unrelated => return Err(ChainError::Parentheses(next.start)),
                    Takes::NoChain => return Err(ChainError::NoChain(next.start)),
                    Takes::Left => break,
                    Takes::Right => {}
                }
            }
            self.position += 1;
            if next.role == ChainRole::Postfix {
                tree = format!("({tree}{})", next.text);
                postfix = Some(next);
            } else {
                tree = format!("({tree} {} {})", next.text, self.expression(Some(next))?);
            }
        }
        Ok(tree)
    }

    /// A prefix stands right of `outer` unless `outer` binds tighter or no path joins them, R-269.
    fn prefix_stands(&self, outer: &ChainToken, prefix: &ChainToken) -> Result<(), ChainError> {
        match self.graph.takes(outer.group, prefix.group) {
            Takes::Hidden => Err(ChainError::Hidden),
            Takes::Unrelated => Err(ChainError::Parentheses(prefix.start)),
            Takes::NoChain => Err(ChainError::NoChain(prefix.start)),
            Takes::Left if outer.group != prefix.group => Err(ChainError::Parentheses(prefix.start)),
            Takes::Left | Takes::Right => Ok(()),
        }
    }
}
