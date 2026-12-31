//! `switch` and the patterns of its arms and guards, R-046, R-212. `switch_lower` takes the scrutinee and the arms, and
//! gives the value of the arm that was taken:
//!
//! 1. `arms_until_guard_lower` takes the arms up to the next one with a guard. A guard may write what the arms after it
//!    match, so those are lowered as a `switch` of their own behind it. Each pattern of an arm becomes a `Clause`: the
//!    tests it still needs and the names it binds.
//! 2. `matching_clause_branch` finds the first clause whose tests all hold.
//!    1. `clause_flatten` turns the pattern of a tuple or a pointer into tests of what is inside.
//!    2. `clauses_group_by_value` takes the clauses that test the same part as the first, by the constant they want.
//!    3. `groups_branch_by_value` writes one IR `switch` over that part and goes on with step 2 in each group.
//!    4. The clauses after them follow once, where no group matched.
//! 3. `clause_arm_lower` gives the names their values and goes to the arm.
//! 4. `arm_lower` writes the guard and the block of the arm.
//!
//! Each clause and each arm stands once in the code, however the patterns overlap. In a body in the place of its call,
//! a `switch` that only traps unless its value is `true` is one row instead, `trap_unless_true` and `check_lower`.
//!
//! For a shader each IR `switch` or branch is a region, and so is all that may go on at one block, which begins right
//! behind it: the join, a shared arm, the arms after a guard, the clauses after a group.

use std::collections::BTreeMap;
use std::ops::Range;

use frontend::check::{Arm, Expression, Guard, Pattern, Shape, Statement};
use frontend::lang;

use super::control::{Entry, Join};
use super::places::is_empty;
use super::{Lowerer, OpenRegion, RegionExit, trap_kind_of};
use crate::codegen_spirv::RegionKind;
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, Type, Value};

/// A value being matched, or a part of one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Subject {
    /// The value, or its address when it is stored; an aggregate's value is a place of its bytes.
    value: Value,
    shape: Shape,
    is_stored: bool,
}
const _: () = assert!(size_of::<Subject>() == 16);

/// The part of a subject at an index of its layout.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Part {
    whole: u32,
    index: u32,
}

/// The value a `switch` or a guard matches and its parts, each computed once on the path being lowered.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Subjects {
    subjects: Vec<Subject>,
    parts: BTreeMap<Part, u32>,
}

/// The pattern a subject must still match.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct PatternTest {
    subject: u32,
    pattern: u32,
}
const _: () = assert!(size_of::<PatternTest>() == 8);

/// A name a pattern gives a subject, `Pattern::Bind` or `Pattern::Point`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BoundName {
    subject: u32,
    name: Pattern,
}
const _: () = assert!(size_of::<BoundName>() == 16);

/// One pattern of an arm, which holds of a value once all its tests do.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Clause {
    arm: usize,
    /// In the order they are written.
    tests: Vec<PatternTest>,
    names: Vec<BoundName>,
}
const _: () = assert!(size_of::<Clause>() == 56);

/// The clauses that want the same value of what is tested.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Group {
    constant: u128,
    clauses: Vec<Clause>,
}
const _: () = assert!(size_of::<Group>() == 48);

/// An arm several patterns lead to, whose block is lowered once.
#[derive(Clone, PartialEq, Eq, Debug)]
struct SharedArm {
    entry: Entry,
    /// Around what may go on at the arm.
    region: OpenRegion,
    /// Where each pattern leaves the value of a local they all bind.
    slots: BTreeMap<u32, Value>,
}

/// What an IR `switch` tells a subject's values apart by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct TestedValue {
    value: Value,
    class: Class,
}

/// What a `meta.trap` says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Trap {
    kind: lang::TrapKind,
    /// Where its message lies in the text of the body.
    message: [u32; 2],
}

/// A `switch` being lowered.
struct Matching<'input> {
    subjects: Subjects,
    arms: &'input [Arm],
    /// The arms being lowered that have several patterns, by their index.
    shared: BTreeMap<usize, SharedArm>,
    /// The blocks tried once some clauses do not hold, named by their index here.
    entries: Vec<Entry>,
    /// Where the guard of the last arm goes on when it does not hold, an index into `entries`.
    guard_failed: usize,
    join: Join,
    /// Where the `switch` stands.
    site: u32,
}

impl TestedValue {
    /// The region of the instruction `tested_value_branch` ends the block with.
    fn region_kind(self) -> RegionKind {
        if self.class == Class::B8 { RegionKind::If } else { RegionKind::Switch }
    }
}

impl Subjects {
    fn from_whole_value(value: Value, shape: Shape) -> Self {
        Self { subjects: vec![Subject { value, shape, is_stored: false }], parts: BTreeMap::new() }
    }

    fn get(&self, subject: u32) -> Subject {
        self.subjects[subject as usize]
    }

    fn part_add(&mut self, part: Part, subject: Subject) -> u32 {
        let index = self.subjects.len() as u32;
        self.subjects.push(subject);
        self.parts.insert(part, index);
        index
    }

    fn count(&self) -> u32 {
        self.subjects.len() as u32
    }

    /// Forgets the parts computed since there were `count` subjects: they are on a path that ended.
    fn parts_forget(&mut self, count: u32) {
        self.parts.retain(|_, subject| *subject < count);
    }
}

impl Lowerer<'_, '_> {
    /// `switch`. The checker holds that the arms take every value the program can build. One left at the end is a value
    /// its type does not have, R-329, a variant without a value that memory from C holds, R-046, or one a guard changed
    /// so that no arm after it takes it, R-276, and traps.
    pub(super) fn switch_lower(&mut self, shape: Shape, scrutinee: u32, arms: [u32; 2], site: u32) -> Option<Value> {
        let arms = &self.input.body.arms[arms[0] as usize..arms[1] as usize];
        let value = self.expression(scrutinee)?;
        if self.inlined.is_some()
            && let Some(trap) = self.trap_unless_true(arms)
        {
            self.check_lower(value, trap, site);
            return Some(Value::NONE);
        }
        let mut matching = Matching {
            subjects: Subjects::from_whole_value(value, self.wanted_shape(scrutinee)),
            arms,
            shared: BTreeMap::new(),
            entries: Vec::new(),
            guard_failed: 0,
            join: self.join_open(shape),
            site,
        };
        let region = self.region_open(RegionKind::Block);
        let mut start = 0;
        while start < arms.len() {
            let guarded = arms[start..].iter().position(|arm| arm.guards[0] != arm.guards[1]);
            let end = guarded.map_or(arms.len(), |guarded| start + guarded + 1);
            self.arms_until_guard_lower(&mut matching, start..end);
            let guard_failed = matching.entries[matching.guard_failed];
            if !guard_failed.entered {
                self.region_around_close(region, RegionExit::through(&matching.join.entry));
                return self.join_close(matching.join);
            }
            self.entry_begin(guard_failed, &[]);
            start = end;
        }
        self.none_taken_trap(site);
        self.region_around_close(region, RegionExit::through(&matching.join.entry));
        self.join_close(matching.join)
    }

    /// The trap of `case true: {}; case false: { meta.trap(...); };`, with which `std` checks an index.
    fn trap_unless_true(&self, arms: &[Arm]) -> Option<Trap> {
        let body = &self.input.body;
        let [passed, failed] = arms else { return None };
        if !self.arm_takes(passed, true) || !self.arm_takes(failed, false) {
            return None;
        }
        let passed = body.blocks[passed.block as usize];
        if passed.statements[0] != passed.statements[1] || passed.value.is_some() {
            return None;
        }
        let failed = body.blocks[failed.block as usize];
        let statements = &body.statements[failed.statements[0] as usize..failed.statements[1] as usize];
        let [Statement::Expression(trap)] = *statements else { return None };
        match body.expressions[trap as usize] {
            Expression::Trap { kind, start, end } => Some(Trap { kind, message: [start, end] }),
            _ => None,
        }
    }

    /// Whether an arm is `case <wanted>` without a guard.
    fn arm_takes(&self, arm: &Arm, wanted: bool) -> bool {
        let is_alone = arm.patterns[1] - arm.patterns[0] == 1 && arm.guards[0] == arm.guards[1];
        is_alone && self.input.body.patterns[arm.patterns[0] as usize] == Pattern::Boolean(wanted)
    }

    /// Traps unless the `b8` is `true`, in one row where a `switch` takes three blocks: a body in the place of its call
    /// is lowered once for each index of the program.
    fn check_lower(&mut self, condition: Value, trap: Trap, site: u32) {
        let holds = self.truth(condition);
        let message = self.trap_message(trap.message[0], trap.message[1]);
        let outer = self.builder.site_set(site);
        self.builder.check(holds, trap_kind_of(trap.kind), Some(message));
        self.builder.site_set(outer);
    }

    /// Ends the path of a value that no arm takes, at the `switch`.
    fn none_taken_trap(&mut self, site: u32) {
        let outer = self.builder.site_set(site);
        self.builder.trap(TrapKind::Tag, None);
        self.builder.site_set(outer);
    }

    /// The arms of a range, all but the last without a guard.
    fn arms_until_guard_lower(&mut self, matching: &mut Matching<'_>, arms: Range<usize>) {
        let region = self.region_open(RegionKind::Block);
        let mut clauses = Vec::new();
        for index in arms.clone() {
            let patterns = matching.arms[index].patterns;
            for pattern in patterns[0]..patterns[1] {
                clauses.push(Clause {
                    arm: index,
                    tests: vec![PatternTest { subject: 0, pattern }],
                    names: Vec::new(),
                });
            }
        }
        // The shared arms follow in order, so the region before the last one lies around those before the others.
        for index in arms.rev() {
            let patterns = matching.arms[index].patterns;
            if patterns[1] - patterns[0] > 1 {
                let shared = self.shared_arm(patterns[0]);
                matching.shared.insert(index, shared);
            }
        }
        matching.guard_failed = matching.entries.len();
        matching.entries.push(self.entry());
        self.matching_clause_branch(matching, clauses, matching.guard_failed);
        for (index, shared) in std::mem::take(&mut matching.shared) {
            self.region_around_close(shared.region, RegionExit::through(&shared.entry));
            self.shared_arm_lower(matching, index, &shared);
        }
        self.region_around_close(region, RegionExit::through(&matching.entries[matching.guard_failed]));
        matching.subjects.parts_forget(1);
    }

    // ------------------------------------------------------------------------------------------------------- clauses

    /// Ends the block at the arm of the first clause that holds, or else at the entry `none_matched`.
    fn matching_clause_branch(&mut self, matching: &mut Matching<'_>, mut clauses: Vec<Clause>, none_matched: usize) {
        let count = matching.subjects.count();
        let mut readable = 0;
        while readable < clauses.len() && self.clause_flatten(&mut matching.subjects, &mut clauses[readable]) {
            readable += 1;
        }
        if readable < clauses.len() {
            clauses.truncate(readable);
            return self.clauses_before_trap(matching, clauses);
        }
        let Some(first) = clauses.first() else {
            return self.jump(&mut matching.entries[none_matched]);
        };
        let Some(test) = first.tests.first() else {
            return self.clause_arm_lower(matching, &clauses[0]);
        };
        let tested = test.subject;
        // The clauses past the first that does not test it are tried where none of these hold.
        let is_tested = |clause: &Clause| clause.tests.iter().any(|test| test.subject == tested);
        let together = clauses.iter().position(|clause| !is_tested(clause)).unwrap_or(clauses.len());
        let later = clauses.split_off(together);
        let group_failed = if later.is_empty() {
            none_matched
        } else {
            matching.entries.push(self.entry());
            matching.entries.len() - 1
        };
        let groups = self.clauses_group_by_value(clauses, tested);
        if group_failed == none_matched {
            self.groups_branch_by_value(matching, groups, tested, none_matched);
        } else {
            let region = self.region_open(RegionKind::Block);
            self.groups_branch_by_value(matching, groups, tested, group_failed);
            let later_entry = matching.entries[group_failed];
            self.region_around_close(region, RegionExit::through(&later_entry));
            if later_entry.entered {
                self.entry_begin(later_entry, &[]);
                self.matching_clause_branch(matching, later, none_matched);
            }
        }
        matching.subjects.parts_forget(count);
    }

    /// Tries the clauses before one that reads a value of a type without values, and traps where that one would.
    fn clauses_before_trap(&mut self, matching: &mut Matching<'_>, clauses: Vec<Clause>) {
        if !clauses.is_empty() {
            let none_matched = matching.entries.len();
            matching.entries.push(self.entry());
            let region = self.region_open(RegionKind::Block);
            self.matching_clause_branch(matching, clauses, none_matched);
            self.region_around_close(region, RegionExit::through(&matching.entries[none_matched]));
            if !matching.entries[none_matched].entered {
                return;
            }
            self.entry_begin(matching.entries[none_matched], &[]);
        }
        self.none_taken_trap(matching.site);
    }

    /// The clauses by the value they want of the subject `tested`, in the order each value is first wanted.
    fn clauses_group_by_value(&self, clauses: Vec<Clause>, tested: u32) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of: BTreeMap<u128, usize> = BTreeMap::new();
        for clause in clauses {
            let test = clause.tests.iter().find(|test| test.subject == tested);
            let constant = self.pattern_constant(test.expect("a grouped clause tests the subject").pattern);
            let group = *group_of.entry(constant).or_insert(groups.len());
            if group == groups.len() {
                groups.push(Group { constant, clauses: Vec::new() });
            }
            groups[group].clauses.push(clause);
        }
        groups
    }

    /// One IR `switch` over the subject `tested`, and each group matched on by what its clauses still test.
    fn groups_branch_by_value(
        &mut self,
        matching: &mut Matching<'_>,
        mut groups: Vec<Group>,
        tested: u32,
        none_matched: usize,
    ) {
        let mut cases = Vec::with_capacity(groups.len());
        let mut entries = Vec::with_capacity(groups.len());
        for group in &groups {
            let mut entry = self.entry();
            // A pattern that leaves nothing to do before a shared arm goes there at once.
            let block = match self.shared_arm_of_finished_clause(matching, &group.clauses[0]) {
                Some(shared) => Self::enter(&mut shared.entry),
                None => Self::enter(&mut entry),
            };
            cases.push((group.constant, block));
            entries.push(entry);
        }
        let tested_value = self.tested_value_load(matching.subjects.get(tested));
        let region = self.region_open(tested_value.region_kind());
        self.tested_value_branch(tested_value, &cases, &mut matching.entries[none_matched]);
        for (group, entry) in groups.iter_mut().zip(entries) {
            if !entry.entered {
                continue;
            }
            self.entry_begin(entry, &[]);
            let count = matching.subjects.count();
            for clause in &mut group.clauses {
                self.passed_test_replace_by_payload(&mut matching.subjects, clause, tested);
            }
            self.matching_clause_branch(matching, std::mem::take(&mut group.clauses), none_matched);
            matching.subjects.parts_forget(count);
        }
        self.region_close(region, RegionExit::Nowhere);
    }

    /// The shared arm of a clause whose one test is all that stands before it.
    fn shared_arm_of_finished_clause<'a>(
        &self,
        matching: &'a mut Matching<'_>,
        clause: &Clause,
    ) -> Option<&'a mut SharedArm> {
        let [test] = clause.tests.as_slice() else { return None };
        if !clause.names.is_empty() || self.payload_pattern(test.pattern).is_some() {
            return None;
        }
        matching.shared.get_mut(&clause.arm)
    }

    /// Ends the block at the case of the tested value, or else at `none_matched`.
    fn tested_value_branch(&mut self, tested: TestedValue, cases: &[(u128, u32)], none_matched: &mut Entry) {
        // A `b8` is `false` or `true`, so it takes no third way.
        if tested.class == Class::B8 {
            let block_of = |wanted: u128| cases.iter().find(|(value, _)| *value == wanted).map(|&(_, block)| block);
            let then = block_of(1).unwrap_or_else(|| Self::enter(none_matched));
            let otherwise = block_of(0).unwrap_or_else(|| Self::enter(none_matched));
            let holds = self.truth(tested.value);
            return self.builder.branch(holds, (then, &[]), (otherwise, &[]));
        }
        let none_matched = Self::enter(none_matched);
        self.builder.switch_without_arguments(tested.value, none_matched, cases);
    }

    /// Leaves a clause with only the tests that tell values apart: a tuple's pattern becomes those of its parts and a
    /// pointer's that of what it points to, each in its place, and a name goes to the names. `false` when it reads a
    /// value of a type that has none, R-215: the program builds none, and memory from C has no bytes for it.
    fn clause_flatten(&mut self, subjects: &mut Subjects, clause: &mut Clause) -> bool {
        let input = self.input;
        let is_flat = |test: &PatternTest| {
            let pattern = input.body.patterns[test.pattern as usize];
            let tells_values_apart =
                matches!(pattern, Pattern::Integer(_) | Pattern::Boolean(_) | Pattern::Variant { .. });
            tells_values_apart && subjects.get(test.subject).shape != Shape::Never
        };
        if clause.tests.iter().all(is_flat) {
            return true;
        }
        let mut waiting = std::mem::take(&mut clause.tests);
        waiting.reverse();
        while let Some(test) = waiting.pop() {
            let subject = test.subject;
            let pattern = input.body.patterns[test.pattern as usize];
            if subjects.get(subject).shape == Shape::Never && self.pattern_reads(pattern) {
                return false;
            }
            match pattern {
                Pattern::Any => {}
                name @ (Pattern::Bind(_) | Pattern::Point(_)) => clause.names.push(BoundName { subject, name }),
                Pattern::Parts(patterns) => {
                    let patterns = input.body.list(patterns);
                    for (index, &pattern) in patterns.iter().enumerate().rev() {
                        if input.body.patterns[pattern as usize] != Pattern::Any {
                            let subject =
                                self.part_subject(subjects, Part { whole: subject, index: index as u32 }, pattern);
                            waiting.push(PatternTest { subject, pattern });
                        }
                    }
                }
                Pattern::Pointee(pattern) => {
                    let subject = self.pointee_subject(subjects, subject, pattern);
                    waiting.push(PatternTest { subject, pattern });
                }
                Pattern::Whole { name, pattern } => {
                    waiting.extend([PatternTest { subject, pattern }, PatternTest { subject, pattern: name }]);
                }
                Pattern::Integer(_) | Pattern::Boolean(_) | Pattern::Variant { .. } => clause.tests.push(test),
            }
        }
        true
    }

    /// Whether a pattern reads bytes of the value it matches: `_` does not, nor a name that points to the value.
    fn pattern_reads(&self, pattern: Pattern) -> bool {
        let body = &self.input.body;
        match pattern {
            Pattern::Any | Pattern::Point(_) => false,
            Pattern::Parts(parts) => body.list(parts).iter().any(|&part| body.patterns[part as usize] != Pattern::Any),
            _ => true,
        }
    }

    /// Takes the test of `tested` from a clause it holds of: the test of a variant's payload stands in its place.
    fn passed_test_replace_by_payload(&mut self, subjects: &mut Subjects, clause: &mut Clause, tested: u32) {
        let Some(at) = clause.tests.iter().position(|test| test.subject == tested) else { return };
        let Some(payload) = self.payload_pattern(clause.tests[at].pattern) else {
            clause.tests.remove(at);
            return;
        };
        let subject = match subjects.get(tested).shape {
            // A `?*T` is its payload, R-254.
            Shape::Pointer => tested,
            _ => self.part_subject(subjects, Part { whole: tested, index: payload.index }, payload.pattern),
        };
        clause.tests[at] = PatternTest { subject, pattern: payload.pattern };
    }

    // ------------------------------------------------------------------------------------------------------ subjects

    fn part_subject(&mut self, subjects: &mut Subjects, part: Part, pattern: u32) -> u32 {
        if let Some(&known) = subjects.parts.get(&part) {
            return known;
        }
        let whole = subjects.get(part.whole);
        let shape = self.input.patterns[pattern as usize];
        let value = match is_empty(shape) {
            true => Value::NONE,
            false => self.builder.field(self.ir_type(whole.shape), whole.value, part.index),
        };
        subjects.part_add(part, Subject { value, shape, is_stored: true })
    }

    /// What a pointer points to, its only part.
    fn pointee_subject(&mut self, subjects: &mut Subjects, pointer: u32, pattern: u32) -> u32 {
        let part = Part { whole: pointer, index: 0 };
        if let Some(&known) = subjects.parts.get(&part) {
            return known;
        }
        let value = self.subject_value(subjects.get(pointer));
        let shape = self.input.patterns[pattern as usize];
        subjects.part_add(part, Subject { value, shape, is_stored: true })
    }

    fn subject_value(&mut self, subject: Subject) -> Value {
        if is_empty(subject.shape) {
            return Value::NONE;
        }
        if subject.is_stored { self.builder.load(self.ir_type(subject.shape), subject.value) } else { subject.value }
    }

    /// A union's tag, the variant a `?*T` or a `?T` over a niche holds, or the value itself.
    fn tested_value_load(&mut self, subject: Subject) -> TestedValue {
        // The null address is `none`, variant 1 of a `?*T`, and every other one `some`, variant 0, R-254.
        if subject.shape == Shape::Pointer {
            let pointer = self.subject_value(subject);
            let null = self.zero(subject.shape);
            let is_none = self.builder.compare(Opcode::Equal, pointer, null);
            return self.none_variant(is_none);
        }
        let Shape::Aggregate(aggregate) = subject.shape else {
            let class = self.ir_type(subject.shape).as_class().expect("a pattern tells scalars apart");
            return TestedValue { value: self.subject_value(subject), class };
        };
        let class = self.tag_class(subject.shape);
        let Some(none) = self.input.niche(aggregate) else {
            let tag = self.builder.field(self.ir_type(subject.shape), subject.value, 0);
            return TestedValue { value: self.builder.load(Type::class(class), tag), class };
        };
        let place = self.niche_place(aggregate, subject.value);
        let value = self.builder.load(Type::class(class), place);
        let none = self.builder.integer(class, none);
        let is_none = self.builder.compare(Opcode::Equal, value, none);
        self.none_variant(is_none)
    }

    /// The variant of an option without a tag: `none` is variant 1 and `some` variant 0.
    fn none_variant(&mut self, is_none: Value) -> TestedValue {
        TestedValue { value: self.builder.unary(Opcode::Convert, Type::class(Class::B8), is_none), class: Class::B8 }
    }

    /// The constant a flattened pattern wants of what it tests.
    fn pattern_constant(&self, pattern: u32) -> u128 {
        let body = &self.input.body;
        body.pattern_value(body.patterns[pattern as usize]).expect("a flattened pattern tells values apart")
    }

    /// The pattern of a variant's payload that is still to test.
    fn payload_pattern(&self, pattern: u32) -> Option<PayloadPattern> {
        let patterns = &self.input.body.patterns;
        let Pattern::Variant { index, payload: Some(payload) } = patterns[pattern as usize] else { return None };
        // The tag is the first part of a union's layout.
        (patterns[payload as usize] != Pattern::Any).then_some(PayloadPattern { index: index + 1, pattern: payload })
    }

    // ---------------------------------------------------------------------------------------------------------- arms

    /// An arm several patterns lead to, with a slot for each local that `pattern`, the first, binds as they all do.
    fn shared_arm(&mut self, pattern: u32) -> SharedArm {
        let input = self.input;
        let mut slots = BTreeMap::new();
        let mut waiting = vec![pattern];
        while let Some(pattern) = waiting.pop() {
            match input.body.patterns[pattern as usize] {
                Pattern::Bind(local) | Pattern::Point(local) => {
                    let shape = input.locals[local as usize];
                    if !is_empty(shape) {
                        slots.insert(local, self.builder.local(self.ir_type(shape)));
                    }
                }
                Pattern::Parts(patterns) => waiting.extend(input.body.list(patterns)),
                Pattern::Whole { name, pattern } => waiting.extend([name, pattern]),
                Pattern::Pointee(pattern) | Pattern::Variant { payload: Some(pattern), .. } => waiting.push(pattern),
                Pattern::Any | Pattern::Integer(_) | Pattern::Boolean(_) | Pattern::Variant { payload: None, .. } => {}
            }
        }
        SharedArm { entry: self.entry(), region: self.region_open(RegionKind::Block), slots }
    }

    fn shared_arm_lower(&mut self, matching: &mut Matching<'_>, arm: usize, shared: &SharedArm) {
        if !shared.entry.entered {
            return;
        }
        self.entry_begin(shared.entry, &[]);
        for (&local, &slot) in &shared.slots {
            let value = self.builder.load(self.ir_type(self.input.locals[local as usize]), slot);
            self.local_define(local, value);
        }
        self.arm_lower(matching, arm);
    }

    /// Gives the names of a clause that holds their values and goes on at its arm.
    fn clause_arm_lower(&mut self, matching: &mut Matching<'_>, clause: &Clause) {
        let Some(shared) = matching.shared.get_mut(&clause.arm) else {
            self.clause_names_define(&matching.subjects, clause);
            return self.arm_lower(matching, clause.arm);
        };
        for bound in &clause.names {
            let (local, value) = self.name_value(matching.subjects.get(bound.subject), bound.name);
            if let Some(&slot) = shared.slots.get(&local) {
                self.value_store(self.input.locals[local as usize], slot, value);
            }
        }
        self.jump(&mut shared.entry);
    }

    fn clause_names_define(&mut self, subjects: &Subjects, clause: &Clause) {
        for bound in &clause.names {
            let (local, value) = self.name_value(subjects.get(bound.subject), bound.name);
            self.local_define(local, value);
        }
    }

    /// The local a name is and its value: the subject's, or its address where the pattern looked through a pointer.
    fn name_value(&mut self, subject: Subject, name: Pattern) -> (u32, Value) {
        match name {
            Pattern::Bind(local) => (local, self.subject_value(subject)),
            // A value without bytes has no address of its own, and none that is read.
            Pattern::Point(local) if is_empty(subject.shape) => (local, self.dangling(subject.shape)),
            Pattern::Point(local) => (local, subject.value),
            _ => panic!("{name:?} binds no name"),
        }
    }

    /// An arm's guard and block, whose value it hands to the join.
    fn arm_lower(&mut self, matching: &mut Matching<'_>, arm: usize) {
        let mut guard_regions: Vec<OpenRegion> = Vec::new();
        self.arm_lower_in_regions(matching, arm, &mut guard_regions);
        for region in guard_regions {
            self.region_close(region, RegionExit::Nowhere);
        }
    }

    /// `arm_lower`, the region of each branch of the guard added to `guard_regions`, which end where the arm does.
    fn arm_lower_in_regions(&mut self, matching: &mut Matching<'_>, arm: usize, guard_regions: &mut Vec<OpenRegion>) {
        let input = self.input;
        let arm = matching.arms[arm];
        for guard in &input.body.guards[arm.guards[0] as usize..arm.guards[1] as usize] {
            let otherwise = &mut matching.entries[matching.guard_failed];
            let is_open = match *guard {
                Guard::Condition(condition) => self.guard_condition_lower(condition, otherwise, guard_regions),
                Guard::Let { value, pattern } => {
                    self.guard_let_lower(value, pattern, otherwise, matching.site, guard_regions)
                }
            };
            if !is_open {
                return;
            }
        }
        if let Some(value) = self.block_run(arm.block) {
            self.join_enter(&mut matching.join, value);
        }
    }

    /// Goes on where the condition holds and else at `otherwise`; `false` when it ended the path.
    fn guard_condition_lower(
        &mut self,
        condition: u32,
        otherwise: &mut Entry,
        guard_regions: &mut Vec<OpenRegion>,
    ) -> bool {
        let Some(condition) = self.expression(condition) else { return false };
        let holds = self.truth(condition);
        guard_regions.push(self.continue_where(holds, otherwise));
        true
    }

    /// Goes on with the pattern's names where the value matches it and else at `otherwise`; `false` when the path
    /// ended. A value the pattern cannot read traps at `site`, the `switch`'s.
    fn guard_let_lower(
        &mut self,
        value: u32,
        pattern: u32,
        otherwise: &mut Entry,
        site: u32,
        guard_regions: &mut Vec<OpenRegion>,
    ) -> bool {
        let shape = self.wanted_shape(value);
        let Some(value) = self.expression(value) else { return false };
        let mut subjects = Subjects::from_whole_value(value, shape);
        let mut clause = Clause { tests: vec![PatternTest { subject: 0, pattern }], ..Clause::default() };
        loop {
            if !self.clause_flatten(&mut subjects, &mut clause) {
                self.none_taken_trap(site);
                return false;
            }
            let Some(&test) = clause.tests.first() else { break };
            let tested = self.tested_value_load(subjects.get(test.subject));
            let wanted = self.builder.integer(tested.class, self.pattern_constant(test.pattern));
            let holds = self.builder.compare(Opcode::Equal, tested.value, wanted);
            guard_regions.push(self.continue_where(holds, otherwise));
            self.passed_test_replace_by_payload(&mut subjects, &mut clause, test.subject);
        }
        self.clause_names_define(&subjects, &clause);
        true
    }

    /// Goes on where `holds` and else at `otherwise`; the region of the branch lasts for as long as its path.
    fn continue_where(&mut self, holds: Value, otherwise: &mut Entry) -> OpenRegion {
        let region = self.region_open(RegionKind::If);
        let mut then = self.entry();
        self.builder.branch(holds, (Self::enter(&mut then), &[]), (Self::enter(otherwise), &[]));
        self.entry_begin(then, &[]);
        region
    }
}

/// The pattern of a payload and its part of the union's layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct PayloadPattern {
    index: u32,
    pattern: u32,
}
