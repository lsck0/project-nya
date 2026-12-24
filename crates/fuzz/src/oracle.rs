//! The oracle of `tests/oracle/`, R-191, from P3, PROJECT_SPEC, How a module moves: for each ported file
//! `tests/oracle/pins.nc` pins, the commit of the C nyangine it was ported from, built in a worktree of the C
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

use std::collections::BTreeSet;
#[cfg(feature = "backend")]
use std::path::{Path, PathBuf};

use harness::not_supported;
#[cfg(feature = "backend")]
use harness::sim::Platform;
use harness::sim::{Random, Seed};

#[cfg(feature = "backend")]
use crate::executors::Executor;

/// Where one oracle run reads and writes.
#[cfg(feature = "backend")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OracleOptions<'a> {
    /// The `nya` executable whose linked clang builds each C twin and which builds each probe.
    pub nya: &'a Path,
    /// The C nyangine's repository, whose pinned commits are built in worktrees.
    pub nyangine_repository: &'a Path,
    /// `tests/oracle/pins.nc`: each ported file and the C commit it was ported from.
    pub pins_path: &'a Path,
    /// Where the worktrees, the C twins and the probes' builds go.
    pub work_directory: &'a Path,
}

/// One executor's comparison of a probe with its C twin.
#[cfg(feature = "backend")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExecutorReport {
    pub executor: Executor,
    /// The seeds whose typed outputs differed from the C twin's, ascending; empty when every seed agreed.
    pub seeds_disagreeing: Vec<u64>,
}

/// One probe's run: the ported file, the commit it compared against and what each executor gave.
#[cfg(feature = "backend")]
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
#[cfg(feature = "backend")]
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
    /// `.{ field = pattern, ... }`, a field with a `Binding` written `field`, or `field as name` under another name,
    /// never `field = name`; `rest` writes `..`.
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

/// The most values a generated scrutinee has, so that a run of many seeds stays quick.
const SWITCH_VALUES_MAX: usize = 520;

/// A switch of `shape` drawn from `seed`, small enough to stay inside the coverage budget of R-046, its program
/// complete and valid but for the coverage errors the enumerator finds. A concrete switch's scrutinee is any type of
/// `SwitchType` a scrutinee may be, and over an open one the switch ends in exactly one `case _`; a generic one's is a
/// union over the body's `$T`.
///
/// The arms start as a cover of the type, each taking a part of its values, and then lose, gain, join or guard some, so
/// that every verdict comes up often.
pub fn switch_generate(seed: Seed, shape: SwitchShape) -> GeneratedSwitch {
    let mut drawing = SwitchDrawing::new(seed, shape);
    let scrutinee = drawing.scrutinee_draw();
    let is_open = drawing.types[scrutinee.0 as usize].is_open();
    let mut arms: Vec<Arm> = drawing
        .cover_draw(scrutinee, 2)
        .into_iter()
        .map(|pattern| Arm { alternatives: vec![pattern], guarded: false })
        .collect();
    for _ in 0..drawing.random.below(4) {
        drawing.arms_change(&mut arms, scrutinee, is_open);
    }
    if is_open {
        // A cover's last arm takes what the others leave.
        arms.retain(|arm| arm.alternatives.iter().all(|pattern| drawing.pattern_of(*pattern) != &Pattern::Wildcard));
        let wildcard = drawing.pattern_add(Pattern::Wildcard);
        arms.push(Arm { alternatives: vec![wildcard], guarded: false });
    }
    let instances = match shape {
        SwitchShape::Concrete => Vec::new(),
        SwitchShape::Generic => match drawing.random.below(3) {
            0 => vec![SwitchType::Noreturn],
            1 => vec![SwitchType::U8],
            _ => vec![SwitchType::U8, SwitchType::Noreturn],
        },
    };
    let switch = Switch { types: drawing.types, patterns: drawing.patterns, scrutinee, arms };
    switch_render(switch, instances)
}

impl SwitchType {
    fn is_open(&self) -> bool {
        matches!(self, Self::OpenEnum { .. } | Self::U8 | Self::Char | Self::String)
    }
}

/// A switch being drawn: the types and patterns so far.
struct SwitchDrawing {
    random: Random,
    shape: SwitchShape,
    types: Vec<SwitchType>,
    patterns: Vec<Pattern>,
    /// How many names were bound, which numbers the next.
    names_bound: u32,
}

impl SwitchDrawing {
    fn new(seed: Seed, shape: SwitchShape) -> Self {
        let random = Random::from_seed(seed);
        Self { random, shape, types: Vec::new(), patterns: Vec::new(), names_bound: 0 }
    }

    fn type_add(&mut self, switch_type: SwitchType) -> SwitchTypeId {
        self.types.push(switch_type);
        SwitchTypeId(self.types.len() as u32 - 1)
    }

    fn pattern_add(&mut self, pattern: Pattern) -> PatternId {
        self.patterns.push(pattern);
        PatternId(self.patterns.len() as u32 - 1)
    }

    fn pattern_of(&self, pattern: PatternId) -> &Pattern {
        &self.patterns[pattern.0 as usize]
    }

    fn scrutinee_draw(&mut self) -> SwitchTypeId {
        loop {
            self.types.clear();
            let scrutinee = match (self.shape, self.random.below(12)) {
                (SwitchShape::Generic, _) | (_, 0..=5) => self.union_draw(2),
                (_, 6) => self.type_add(SwitchType::Bool),
                (_, 7) => self.enum_draw(false),
                (_, 8) => self.enum_draw(true),
                (_, 9) => self.type_add(SwitchType::U8),
                (_, 10) => self.type_add(SwitchType::Char),
                _ => self.type_add(SwitchType::String),
            };
            if self.value_count(scrutinee) <= SWITCH_VALUES_MAX {
                return scrutinee;
            }
        }
    }

    /// The name of the next declared type, by the position it takes.
    fn type_name(&self, prefix: &str) -> String {
        format!("{prefix}{}", self.types.len())
    }

    fn enum_draw(&mut self, open: bool) -> SwitchTypeId {
        let name = self.type_name("Kind");
        // No two enums share a value's name, by which `type_values` tells whose value a pattern names.
        let position = self.types.len();
        let values = (0..2 + self.random.below(3)).map(|index| format!("e{position}_{index}")).collect();
        self.type_add(if open {
            SwitchType::OpenEnum { name, backing: "u8".to_owned(), values }
        } else {
            SwitchType::Enum { name, values }
        })
    }

    /// A union whose payloads nest at most `depth` types. A generic one's first variant stands without a payload, so
    /// that each instance has a value, and its second one carries the parameter.
    fn union_draw(&mut self, depth: u32) -> SwitchTypeId {
        let is_generic = self.shape == SwitchShape::Generic && depth == 2;
        let mut variants = Vec::new();
        for index in 0..2 + self.random.below(3) {
            let payload = match (is_generic, index) {
                (true, 0) => None,
                (true, 1) => Some(self.type_add(SwitchType::Parameter("T".to_owned()))),
                _ => match self.random.below(10) {
                    0..=2 => None,
                    3 => Some(self.type_add(SwitchType::Noreturn)),
                    _ => Some(self.payload_draw(depth - 1)),
                },
            };
            variants.push(Variant { name: format!("v{index}"), payload });
        }
        // Another variant than the empty ones, so the union has a value.
        if variants.iter().all(|variant| variant.payload.is_some_and(|payload| self.value_count(payload) == 0)) {
            variants.push(Variant { name: "last".to_owned(), payload: None });
        }
        let name = self.type_name("Choice");
        self.type_add(SwitchType::Union { name, variants })
    }

    fn payload_draw(&mut self, depth: u32) -> SwitchTypeId {
        let draws = if depth == 0 { 8 } else { 14 };
        match self.random.below(draws) {
            0..=3 => self.type_add(SwitchType::Bool),
            4 => self.enum_draw(false),
            5 => self.enum_draw(true),
            6 => self.type_add(SwitchType::Char),
            7 if self.random.below(2) == 0 => self.type_add(SwitchType::U8),
            7 => self.type_add(SwitchType::String),
            8..=10 => {
                let parts = (0..2 + self.random.below(2)).map(|_| self.payload_draw(depth - 1)).collect();
                self.type_add(SwitchType::Tuple(parts))
            }
            11..=12 => {
                let count = 1 + self.random.below(3);
                let fields = (0..count).map(|index| (format!("f{index}"), self.payload_draw(depth - 1))).collect();
                let name = (self.random.below(2) == 0).then(|| self.type_name("Record"));
                self.type_add(SwitchType::Struct { name, fields })
            }
            _ => self.union_draw(depth),
        }
    }

    /// How many values the enumerator walks of a type at most, whatever the patterns name.
    fn value_count(&self, switch_type: SwitchTypeId) -> usize {
        let product = |parts: &mut dyn Iterator<Item = SwitchTypeId>| {
            parts.fold(1usize, |count, part| count.saturating_mul(self.value_count(part)))
        };
        match &self.types[switch_type.0 as usize] {
            SwitchType::Bool => 2,
            SwitchType::Enum { values, .. } => values.len(),
            SwitchType::OpenEnum { values, .. } => values.len() + 1,
            SwitchType::U8 => 256,
            SwitchType::Char => CHARACTERS.len() + 1,
            SwitchType::String => STRINGS.len() + 1,
            SwitchType::Union { variants, .. } => variants
                .iter()
                .map(|variant| variant.payload.map_or(1, |payload| self.value_count(payload)))
                .fold(0, usize::saturating_add),
            SwitchType::Tuple(parts) => product(&mut parts.iter().copied()),
            SwitchType::Struct { fields, .. } => product(&mut fields.iter().map(|&(_, field)| field)),
            SwitchType::Parameter(_) => 1,
            SwitchType::Noreturn => 0,
        }
    }

    /// Patterns that take every value of a type together, splitting it at most `depth` types deep.
    fn cover_draw(&mut self, switch_type: SwitchTypeId, depth: u32) -> Vec<PatternId> {
        if depth == 0 {
            return vec![self.any_draw()];
        }
        match self.types[switch_type.0 as usize].clone() {
            SwitchType::Bool => [false, true].map(|value| self.pattern_add(Pattern::Bool(value))).to_vec(),
            SwitchType::Enum { values, .. } => {
                values.into_iter().map(|value| self.pattern_add(Pattern::Name(value))).collect()
            }
            SwitchType::OpenEnum { .. } | SwitchType::Char | SwitchType::String => {
                let mut cover: Vec<PatternId> =
                    (0..self.random.below(3)).map(|_| self.pattern_draw(switch_type, 0)).collect();
                cover.push(self.pattern_add(Pattern::Wildcard));
                cover
            }
            SwitchType::U8 => {
                let cut = 1 + self.random.below(255);
                let inclusive = self.random.below(2) == 0;
                let end = if inclusive { cut - 1 } else { cut };
                vec![
                    self.pattern_add(Pattern::IntegerRange { start: 0, end, inclusive }),
                    self.pattern_add(Pattern::IntegerRange { start: cut, end: 255, inclusive: true }),
                ]
            }
            SwitchType::Union { variants, .. } => {
                let mut cover = Vec::new();
                for Variant { name, payload } in variants {
                    let Some(payload) = payload else {
                        cover.push(self.pattern_add(Pattern::Name(name)));
                        continue;
                    };
                    if self.value_count(payload) == 0 {
                        continue;
                    }
                    let depth = self.random.below(u64::from(depth) + 1) as u32;
                    for payload in self.cover_draw(payload, depth) {
                        cover.push(self.pattern_add(Pattern::Variant { name: name.clone(), payload }));
                    }
                }
                cover
            }
            SwitchType::Tuple(parts) => self.product_cover_draw(&parts, depth, &Pattern::Tuple),
            SwitchType::Struct { fields, .. } => {
                let (names, parts): (Vec<String>, Vec<SwitchTypeId>) = fields.into_iter().unzip();
                let cover = self.product_cover_draw(&parts, depth, &|patterns| Pattern::Struct {
                    fields: names.iter().cloned().zip(patterns).collect(),
                    rest: false,
                });
                if self.random.below(2) == 0 {
                    self.wildcard_fields_drop(&cover);
                }
                cover
            }
            SwitchType::Parameter(_) | SwitchType::Noreturn => vec![self.any_draw()],
        }
    }

    /// A cover of a tuple or a struct by the values of one or two of its parts.
    fn product_cover_draw(
        &mut self,
        parts: &[SwitchTypeId],
        depth: u32,
        whole: &dyn Fn(Vec<PatternId>) -> Pattern,
    ) -> Vec<PatternId> {
        let split = self.random.below(parts.len() as u64) as usize;
        let split_too = self.random.below(parts.len() as u64) as usize;
        let mut rows: Vec<Vec<PatternId>> = vec![Vec::new()];
        for (index, &part) in parts.iter().enumerate() {
            let is_split = index == split || index == split_too;
            let cover = self.cover_draw(part, if is_split { depth } else { 0 });
            rows = rows.iter().flat_map(|row| cover.iter().map(|&pattern| [row, &[pattern][..]].concat())).collect();
        }
        rows.into_iter().map(|row| self.pattern_add(whole(row))).collect()
    }

    /// Writes `..` for the fields that struct patterns match with `_`, where they have any.
    fn wildcard_fields_drop(&mut self, structs: &[PatternId]) {
        let is_wildcard: Vec<bool> = self.patterns.iter().map(|pattern| *pattern == Pattern::Wildcard).collect();
        for id in structs {
            if let Pattern::Struct { fields, rest } = &mut self.patterns[id.0 as usize] {
                let count = fields.len();
                fields.retain(|(_, field)| !is_wildcard[field.0 as usize]);
                *rest = fields.len() < count;
            }
        }
    }

    /// `_` or a name.
    fn any_draw(&mut self) -> PatternId {
        if self.random.below(3) > 0 {
            return self.pattern_add(Pattern::Wildcard);
        }
        self.names_bound += 1;
        self.pattern_add(Pattern::Binding(format!("n{}", self.names_bound)))
    }

    /// Any pattern of a type, nested at most `depth` types deep.
    fn pattern_draw(&mut self, switch_type: SwitchTypeId, depth: u32) -> PatternId {
        let pattern = match self.types[switch_type.0 as usize].clone() {
            SwitchType::Bool => Pattern::Bool(self.random.below(2) == 0),
            SwitchType::Enum { values, .. } | SwitchType::OpenEnum { values, .. } => {
                Pattern::Name(self.one_of(&values).clone())
            }
            SwitchType::U8 if self.random.below(3) > 0 => Pattern::Integer(self.random.below(256)),
            SwitchType::U8 => {
                let start = self.random.below(255);
                let end = start + 1 + self.random.below(255 - start);
                Pattern::IntegerRange { start, end, inclusive: self.random.below(2) == 0 }
            }
            SwitchType::Char if self.random.below(3) > 0 => Pattern::Char(*self.one_of(&CHARACTERS)),
            SwitchType::Char => {
                let start = self.random.below(CHARACTERS.len() as u64 - 1) as usize;
                let end = CHARACTERS[start + 1 + self.random.below((CHARACTERS.len() - start - 1) as u64) as usize];
                Pattern::CharRange { start: CHARACTERS[start], end, inclusive: self.random.below(2) == 0 }
            }
            SwitchType::String => Pattern::String((*self.one_of(&STRINGS)).to_owned()),
            SwitchType::Union { variants, .. } => {
                let Variant { name, payload } = self.one_of(&variants).clone();
                match payload {
                    Some(payload) if self.random.below(5) > 0 => {
                        let payload = self.part_draw(payload, depth);
                        Pattern::Variant { name, payload }
                    }
                    _ => Pattern::Name(name),
                }
            }
            SwitchType::Tuple(parts) => {
                Pattern::Tuple(parts.into_iter().map(|part| self.part_draw(part, depth)).collect())
            }
            SwitchType::Struct { mut fields, .. } => {
                let rest = self.random.below(2) == 0;
                if rest {
                    let left_out = self.random.below(fields.len() as u64) as usize;
                    fields.remove(left_out);
                }
                let fields = fields.into_iter().map(|(name, field)| (name, self.part_draw(field, depth))).collect();
                Pattern::Struct { fields, rest }
            }
            SwitchType::Parameter(_) | SwitchType::Noreturn => return self.any_draw(),
        };
        self.pattern_add(pattern)
    }

    fn part_draw(&mut self, part: SwitchTypeId, depth: u32) -> PatternId {
        if depth == 0 || self.random.below(3) == 0 { self.any_draw() } else { self.pattern_draw(part, depth - 1) }
    }

    fn one_of<'items, Item>(&mut self, items: &'items [Item]) -> &'items Item {
        &items[self.random.below(items.len() as u64) as usize]
    }

    /// Drops, adds, swaps, joins or guards an arm.
    fn arms_change(&mut self, arms: &mut Vec<Arm>, scrutinee: SwitchTypeId, is_open: bool) {
        let at = self.random.below(arms.len() as u64 + 1) as usize;
        let change = self.random.below(6);
        match change {
            0 | 1 if at < arms.len() => {
                arms.remove(at);
            }
            2 => {
                let pattern =
                    if is_open || self.random.below(4) > 0 { self.pattern_draw(scrutinee, 2) } else { self.any_draw() };
                arms.insert(at, Arm { alternatives: vec![pattern], guarded: self.random.below(4) == 0 });
            }
            3 if at + 1 < arms.len() => arms.swap(at, at + 1),
            4 if at + 1 < arms.len() => {
                // Each pattern of an arm binds the same names, so only patterns without one join.
                let joined: Vec<PatternId> = [&arms[at], &arms[at + 1]].map(|arm| arm.alternatives.clone()).concat();
                if !joined.iter().any(|&pattern| self.binds(pattern)) {
                    arms[at].alternatives = joined;
                    arms.remove(at + 1);
                }
            }
            5 if at < arms.len() => arms[at].guarded = true,
            _ => {}
        }
    }

    fn binds(&self, pattern: PatternId) -> bool {
        match self.pattern_of(pattern) {
            Pattern::Binding(_) => true,
            Pattern::Variant { payload, .. } => self.binds(*payload),
            Pattern::Tuple(parts) => parts.iter().any(|&part| self.binds(part)),
            Pattern::Struct { fields, .. } => fields.iter().any(|&(_, field)| self.binds(field)),
            _ => false,
        }
    }
}

/// The characters and strings the patterns name, ascending by code point and by bytes.
const CHARACTERS: [char; 6] = ['a', 'b', 'c', 'd', 'e', 'f'];
const STRINGS: [&str; 4] = ["", "a", "ab", "north"];

/// The complete program of a switch, one arm a line.
fn switch_render(switch: Switch, instances: Vec<SwitchType>) -> GeneratedSwitch {
    let is_generic = !instances.is_empty();
    let mut source = "scope main;\n\n".to_owned();
    for declared in &switch.types {
        source.push_str(&type_declaration(&switch, declared, is_generic));
    }
    let scrutinee = type_text(&switch, switch.scrutinee);
    let argument = if is_generic { "($T)" } else { "" };
    source.push_str(&format!("const classify := fn(value: {scrutinee}{argument}, strict: b8) -> u32 {{\n"));
    let line_next = |source: &str| source.matches('\n').count() as u32 + 1;
    let switch_line = line_next(&source);
    source.push_str("    return switch value {\n");
    let mut arm_lines = Vec::new();
    for (index, arm) in switch.arms.iter().enumerate() {
        arm_lines.push(line_next(&source));
        let patterns: Vec<String> = arm.alternatives.iter().map(|&pattern| pattern_text(&switch, pattern)).collect();
        let guard = if arm.guarded { " if strict" } else { "" };
        source.push_str(&format!("        case {}{guard} {{ {index} }}\n", patterns.join(", ")));
    }
    source.push_str("    };\n};\n");
    if is_generic {
        source.push_str("\nconst main := fn() {\n");
        for (index, instance) in instances.iter().enumerate() {
            let instance = if *instance == SwitchType::Noreturn { "noreturn" } else { "u8" };
            source.push_str(&format!("    let value{index}: {scrutinee}({instance}) = .v0;\n"));
            source.push_str(&format!("    let given{index} := classify(value{index}, true);\n"));
        }
        source.push_str("};\n");
    }
    GeneratedSwitch { switch, instances, source, switch_line, arm_lines }
}

/// The declaration of a nominal type, empty for any other. In a generic program only the scrutinee is generic, since
/// only its own payloads name the parameter.
fn type_declaration(switch: &Switch, declared: &SwitchType, is_generic: bool) -> String {
    let (name, keyword, members): (&str, String, Vec<String>) = match declared {
        SwitchType::Enum { name, values } => (name, "enum".to_owned(), values.clone()),
        SwitchType::OpenEnum { name, backing, values } => (name, format!("enum open {backing}"), values.clone()),
        SwitchType::Union { name, variants } => {
            let is_scrutinee = declared == &switch.types[switch.scrutinee.0 as usize];
            let keyword = if is_generic && is_scrutinee { "union(T: type)" } else { "union" };
            let member = |variant: &Variant| match variant.payload {
                Some(payload) => format!("{}: {}", variant.name, type_text(switch, payload)),
                None => variant.name.clone(),
            };
            (name, keyword.to_owned(), variants.iter().map(member).collect())
        }
        SwitchType::Struct { name: Some(name), fields } => {
            let member = |(name, field): &(String, SwitchTypeId)| format!("{name}: {}", type_text(switch, *field));
            (name, "struct".to_owned(), fields.iter().map(member).collect())
        }
        _ => return String::new(),
    };
    let members: String = members.iter().map(|member| format!("    {member};\n")).collect();
    format!("const {name} := {keyword} {{\n{members}}};\n\n")
}

/// A type where it is used.
fn type_text(switch: &Switch, written: SwitchTypeId) -> String {
    match &switch.types[written.0 as usize] {
        SwitchType::Bool => "b8".to_owned(),
        SwitchType::U8 => "u8".to_owned(),
        SwitchType::Char => "char".to_owned(),
        SwitchType::String => "String".to_owned(),
        SwitchType::Noreturn => "noreturn".to_owned(),
        SwitchType::Enum { name, .. }
        | SwitchType::OpenEnum { name, .. }
        | SwitchType::Union { name, .. }
        | SwitchType::Struct { name: Some(name), .. }
        | SwitchType::Parameter(name) => name.clone(),
        SwitchType::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(|&part| type_text(switch, part)).collect();
            format!("({})", parts.join(", "))
        }
        SwitchType::Struct { name: None, fields } => {
            let fields: String =
                fields.iter().map(|(name, field)| format!("{name}: {}; ", type_text(switch, *field))).collect();
            format!("struct {{ {fields}}}")
        }
    }
}

fn pattern_text(switch: &Switch, pattern: PatternId) -> String {
    let range = |inclusive: bool| if inclusive { "..=" } else { ".." };
    match &switch.patterns[pattern.0 as usize] {
        Pattern::Wildcard => "_".to_owned(),
        Pattern::Binding(name) => name.clone(),
        Pattern::Bool(value) => value.to_string(),
        Pattern::Integer(value) => value.to_string(),
        Pattern::Char(character) => format!("'{character}'"),
        Pattern::String(text) => format!("\"{text}\""),
        Pattern::IntegerRange { start, end, inclusive } => format!("{start}{}{end}", range(*inclusive)),
        Pattern::CharRange { start, end, inclusive } => format!("'{start}'{}'{end}'", range(*inclusive)),
        Pattern::Name(name) => format!(".{name}"),
        Pattern::Variant { name, payload } => format!(".{name}({})", pattern_text(switch, *payload)),
        Pattern::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(|&part| pattern_text(switch, part)).collect();
            format!("({})", parts.join(", "))
        }
        Pattern::Struct { fields, rest } => {
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(name, field)| match &switch.patterns[field.0 as usize] {
                    Pattern::Binding(binding) => format!("{name} as {binding}"),
                    _ => format!("{name} = {}", pattern_text(switch, *field)),
                })
                .collect();
            if *rest {
                parts.push("..".to_owned());
            }
            format!(".{{ {} }}", parts.join(", "))
        }
    }
}

/// A value the enumerator tries.
#[derive(Clone, Debug)]
enum SwitchValue {
    Bool(bool),
    /// An enum's value, or a union's variant with its payload.
    Named(String, Option<Box<SwitchValue>>),
    Integer(u64),
    Char(char),
    String(String),
    Tuple(Vec<SwitchValue>),
    Struct(Vec<(String, SwitchValue)>),
    /// The one value no pattern names, or a type parameter's.
    Unnamed,
}

/// The brute-force enumerator: every value of the scrutinee's type, tried against the arms in order.
pub fn switch_enumerate(switch: &Switch) -> Coverage {
    let mut reached = vec![false; switch.arms.len()];
    let mut missing = None;
    for value in type_values(switch, switch.scrutinee) {
        let mut is_taken = false;
        for (arm, reached) in switch.arms.iter().zip(&mut reached) {
            if arm.alternatives.iter().any(|&pattern| pattern_matches(switch, pattern, &value)) {
                *reached = true;
                if !arm.guarded {
                    is_taken = true;
                    break;
                }
            }
        }
        if !is_taken && missing.is_none() {
            missing = Some(value_text(&value));
        }
    }
    if switch.types[switch.scrutinee.0 as usize].is_open()
        && let Some(required) = reached.last_mut()
    {
        *required = true;
    }
    let unreachable = (0..).zip(reached).filter(|&(_, reached)| !reached).map(|(arm, _)| arm).collect();
    Coverage { missing, unreachable }
}

/// The patterns that stand in an arm, those inside others among them. What any of them names is a value of its own
/// wherever the type stands.
fn patterns_written(switch: &Switch) -> Vec<&Pattern> {
    let mut waiting: Vec<PatternId> = switch.arms.iter().flat_map(|arm| arm.alternatives.iter().copied()).collect();
    let mut written = Vec::new();
    while let Some(PatternId(index)) = waiting.pop() {
        let pattern = &switch.patterns[index as usize];
        match pattern {
            Pattern::Variant { payload, .. } => waiting.push(*payload),
            Pattern::Tuple(parts) => waiting.extend(parts),
            Pattern::Struct { fields, .. } => waiting.extend(fields.iter().map(|&(_, field)| field)),
            _ => {}
        }
        written.push(pattern);
    }
    written
}

/// The values of a type in R-046's order.
fn type_values(switch: &Switch, written: SwitchTypeId) -> Vec<SwitchValue> {
    match &switch.types[written.0 as usize] {
        SwitchType::Bool => [false, true].map(SwitchValue::Bool).to_vec(),
        SwitchType::Enum { values, .. } => values.iter().map(|value| SwitchValue::Named(value.clone(), None)).collect(),
        SwitchType::OpenEnum { values, .. } => {
            let names = patterns_written(switch);
            let is_named = |value: &&String| names.contains(&&Pattern::Name((*value).clone()));
            let named = values.iter().filter(is_named).map(|value| SwitchValue::Named(value.clone(), None));
            named.chain([SwitchValue::Unnamed]).collect()
        }
        SwitchType::U8 => (0..256).map(SwitchValue::Integer).collect(),
        SwitchType::Char => {
            let mut named = BTreeSet::new();
            for pattern in patterns_written(switch) {
                match *pattern {
                    Pattern::Char(character) => drop(named.insert(character)),
                    Pattern::CharRange { start, end, inclusive } => {
                        named.extend((start..=end).filter(|&character| inclusive || character < end));
                    }
                    _ => {}
                }
            }
            named.into_iter().map(SwitchValue::Char).chain([SwitchValue::Unnamed]).collect()
        }
        SwitchType::String => {
            let texts = patterns_written(switch).into_iter().filter_map(|pattern| match pattern {
                Pattern::String(text) => Some(text.clone()),
                _ => None,
            });
            let named: BTreeSet<String> = texts.collect();
            named.into_iter().map(SwitchValue::String).chain([SwitchValue::Unnamed]).collect()
        }
        SwitchType::Union { variants, .. } => {
            let mut values = Vec::new();
            for Variant { name, payload } in variants {
                match payload {
                    None => values.push(SwitchValue::Named(name.clone(), None)),
                    Some(payload) => values.extend(
                        type_values(switch, *payload)
                            .into_iter()
                            .map(|payload| SwitchValue::Named(name.clone(), Some(Box::new(payload)))),
                    ),
                }
            }
            values
        }
        SwitchType::Tuple(parts) => {
            parts_values(switch, parts.iter().copied()).into_iter().map(SwitchValue::Tuple).collect()
        }
        SwitchType::Struct { fields, .. } => parts_values(switch, fields.iter().map(|&(_, field)| field))
            .into_iter()
            .map(|values| SwitchValue::Struct(fields.iter().map(|(name, _)| name.clone()).zip(values).collect()))
            .collect(),
        SwitchType::Parameter(_) => vec![SwitchValue::Unnamed],
        SwitchType::Noreturn => Vec::new(),
    }
}

/// Every combination of the parts' values, the first part's varying slowest.
fn parts_values(switch: &Switch, parts: impl Iterator<Item = SwitchTypeId>) -> Vec<Vec<SwitchValue>> {
    parts.fold(vec![Vec::new()], |rows, part| {
        let values = type_values(switch, part);
        rows.iter().flat_map(|row| values.iter().map(|value| [row, &[value.clone()][..]].concat())).collect()
    })
}

fn pattern_matches(switch: &Switch, pattern: PatternId, value: &SwitchValue) -> bool {
    match (&switch.patterns[pattern.0 as usize], value) {
        (Pattern::Wildcard | Pattern::Binding(_), _) => true,
        (Pattern::Bool(wanted), SwitchValue::Bool(value)) => wanted == value,
        (Pattern::Integer(wanted), SwitchValue::Integer(value)) => wanted == value,
        (Pattern::Char(wanted), SwitchValue::Char(value)) => wanted == value,
        (Pattern::String(wanted), SwitchValue::String(value)) => wanted == value,
        (Pattern::IntegerRange { start, end, inclusive }, SwitchValue::Integer(value)) => {
            start <= value && (value < end || *inclusive && value == end)
        }
        (Pattern::CharRange { start, end, inclusive }, SwitchValue::Char(value)) => {
            start <= value && (value < end || *inclusive && value == end)
        }
        (Pattern::Name(wanted), SwitchValue::Named(name, _)) => wanted == name,
        (Pattern::Variant { name: wanted, payload }, SwitchValue::Named(name, Some(value))) => {
            wanted == name && pattern_matches(switch, *payload, value)
        }
        (Pattern::Tuple(patterns), SwitchValue::Tuple(values)) => {
            patterns.iter().zip(values).all(|(&pattern, value)| pattern_matches(switch, pattern, value))
        }
        (Pattern::Struct { fields, .. }, SwitchValue::Struct(values)) => fields.iter().all(|(wanted, pattern)| {
            values.iter().any(|(name, value)| name == wanted && pattern_matches(switch, *pattern, value))
        }),
        _ => false,
    }
}

fn value_text(value: &SwitchValue) -> String {
    match value {
        SwitchValue::Bool(value) => value.to_string(),
        SwitchValue::Named(name, None) => format!(".{name}"),
        SwitchValue::Named(name, Some(payload)) => format!(".{name}({})", value_text(payload)),
        SwitchValue::Integer(value) => value.to_string(),
        SwitchValue::Char(character) => format!("'{character}'"),
        SwitchValue::String(text) => format!("\"{text}\""),
        SwitchValue::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(value_text).collect();
            format!("({})", parts.join(", "))
        }
        SwitchValue::Struct(fields) => {
            let fields: Vec<String> =
                fields.iter().map(|(name, value)| format!("{name} = {}", value_text(value))).collect();
            format!(".{{ {} }}", fields.join(", "))
        }
        SwitchValue::Unnamed => "_".to_owned(),
    }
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
    /// The pairs of groups, the tighter first, that a relation lost with an error of its own may have joined.
    pub lost: Vec<[usize; 2]>,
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
    /// The group whose entry did not read, in `GroupGraph::lost` the one after the graph's own: its associativity is
    /// not known either.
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

    fn takes(&self, left: OperatorGroup, right: OperatorGroup) -> Takes {
        use OperatorGroup::{Declared, Hidden, Undeclared, Ungrouped, Unread};
        match (left, right) {
            (Hidden | Undeclared, _) | (_, Hidden | Undeclared) => Takes::Hidden,
            // Two ungrouped operators around an operand are a prefix and a postfix, and the postfix binds first.
            (Ungrouped, Ungrouped) => Takes::Right,
            (Ungrouped, _) => Takes::Left,
            (_, Ungrouped) => Takes::Right,
            (Unread, Unread) => Takes::Hidden,
            (Unread, _) => self.takes(Declared(self.associativities.len()), right),
            (_, Unread) => self.takes(left, Declared(self.associativities.len())),
            (Declared(left), Declared(right)) if left == right => match self.associativities[left] {
                Associates::Left => Takes::Left,
                Associates::Right => Takes::Right,
                Associates::None => Takes::NoChain,
            },
            (Declared(left), Declared(right)) if self.above(left, right) => Takes::Left,
            (Declared(left), Declared(right)) if self.above(right, left) => Takes::Right,
            (Declared(left), Declared(right))
                if self.lost.contains(&[left, right]) || self.lost.contains(&[right, left]) =>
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
