//! Which value no arm of a `switch` takes, and which arms no value reaches, R-046, through patterns nested in patterns.
//! `arms_judge` takes the arms and gives a `Judgement`:
//!
//! 1. Each pattern of an arm becomes a `Row`: the list of the `Test`s a value has to pass, in the order the value is
//!    read. `_` and a name test nothing. A guard may fail, so the row of a guarded arm takes nothing from later ones.
//! 2. `rows_narrow` drops the rows that decide nothing more. A row without a test left reaches its arm. Where no row is
//!    left at all, the values chosen so far are ones no arm takes.
//! 3. `question_open` asks which value stands in the first `Column` that a row tests, and sorts the rows by the value
//!    they want of it.
//! 4. `answer_next` takes the values one by one, in the order R-046 names them. For each it gives the rows that take it
//!    to step 2, with the tests of its payload or parts put before the others, and `rows_follow` goes on to step 3.
//!
//! The first value found this way is the first in R-046's order. A value no row names is like every other such value,
//! so only the first of them is followed. Every row taken to step 2 counts against the budget.
//!
//! A variant whose payload has no value is left out, R-215, except behind a pointer: memory from C may hold it, so an
//! arm may take it. It is followed as an optional value, one that reaches arms and is never missing.

use std::collections::BTreeSet;
use std::fmt::Write;

use super::patterns::{Matched, value_first_write, variant_is_empty};
use super::{Arm, BodyChecker, Pattern, Type};
use crate::database::name_text;
use crate::lang::{Integer, Scalar};
use crate::layout::{LayoutKind, type_layout};

/// The rows the check of one `switch` visits at most, R-046.
pub(super) const ROWS_MAX: u64 = 10_000_000;

const NONE: u32 = u32::MAX;

/// What the coverage check says of a `switch`.
pub(super) enum Judgement {
    Judged {
        /// Whether a value reaches each arm.
        reached: Vec<bool>,
        missing: Option<Missing>,
    },
    /// The check visited `ROWS_MAX` rows and did not end.
    OverBudget,
}

/// The first value no arm takes.
pub(super) struct Missing {
    /// The value as a pattern writes it.
    pub(super) value: String,
    /// The pattern of a `case` that takes it, `_` wherever the arms ask nothing more.
    pub(super) case: String,
}

/// A place in the scrutinee a pattern may test: the scrutinee itself, a payload or a tuple's part.
#[derive(Clone, Copy)]
struct Column {
    written: Type,
    /// Whether a pointer leads to the value the column's patterns test.
    is_behind_pointer: bool,
    /// The column read after this one, `NONE` after the last.
    next: u32,
}
const _: () = assert!(size_of::<Column>() == 12);

/// A pattern that not every value of its column passes.
#[derive(Clone, Copy)]
struct Test {
    column: u32,
    pattern: Pattern,
    /// The row's next test, `NONE` after the last.
    next: u32,
}
const _: () = assert!(size_of::<Test>() == 20);

/// One pattern of an arm, by the tests that are left of it.
#[derive(Clone, Copy)]
struct Row {
    arm: u32,
    guarded: bool,
    first_test: u32,
    /// The row it was made from, before a value was chosen for the column tested last.
    source: u32,
}
const _: () = assert!(size_of::<Row>() == 16);

/// A row that tests the column of a question, by the value it wants there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Wanting {
    value: u128,
    row: u32,
}
const _: () = assert!(size_of::<Wanting>() == 32);

/// Which value stands in a column, asked for some of the rows.
struct Question {
    column: u32,
    /// The type of the column's values, what a pointer leads to for a pointer.
    written: Type,
    /// Whether the arms may leave out every value of the column, given the values chosen before it.
    is_optional: bool,
    matched: Matched,
    /// The rows that test the column, by value and then in order: a range of `Coverage::wanting`. Those whose value is
    /// still to come start at `next_wanting`.
    wanting: [u32; 2],
    next_wanting: u32,
    /// The rows that take any value of the column, in order: a range of `Coverage::indifferent`.
    indifferent: [u32; 2],
    /// The first integer no row names, `None` once it was followed or when the rows name all.
    unnamed: Option<u128>,
    /// The next value of a type with a count of them.
    next_value: u128,
    /// Whether a value was followed that the indifferent rows alone decide: each further one ends as it did.
    indifferent_followed: bool,
    /// The same of an optional value, which says nothing of the values that may be missing.
    indifferent_optional_followed: bool,
    /// The lengths of the arrays when the question was opened, which `answer_next` cuts them back to.
    lengths: Lengths,
}
const _: () = assert!(size_of::<Question>() == 144);

#[derive(Clone, Copy)]
struct Lengths {
    columns: usize,
    tests: usize,
    rows: usize,
    chosen: usize,
}

/// A value to follow, and whether the arms may leave it out.
#[derive(Clone, Copy)]
struct Followed {
    value: u128,
    is_optional: bool,
}

/// The enum values that the patterns of a `switch` name, each by its type's index and its bits. Of an open enum only
/// these count, R-046.
pub(super) type NamedValues = BTreeSet<(u32, u128)>;

/// The arrays the check works in, kept from one `switch` to the next.
#[derive(Default)]
pub(super) struct Coverage {
    columns: Vec<Column>,
    tests: Vec<Test>,
    rows: Vec<Row>,
    wanting: Vec<Wanting>,
    indifferent: Vec<u32>,
    questions: Vec<Question>,
    /// The values the open questions follow, in the order the columns are read; `None` for a column no row tests.
    chosen: Vec<Option<u128>>,
    /// Whether a value reaches each arm.
    reached: Vec<bool>,
    /// The patterns of each arm, as ranges of `CheckedBody::patterns`.
    arm_patterns: Vec<[u32; 2]>,
    /// `None` until a question over an open enum or a missing value asks for them.
    named: Option<NamedValues>,
    rows_visited: u64,
    missing: Option<Missing>,
}

impl Coverage {
    fn clear(&mut self, arm_count: usize) {
        self.columns.clear();
        self.tests.clear();
        self.rows.clear();
        self.wanting.clear();
        self.indifferent.clear();
        self.questions.clear();
        self.chosen.clear();
        self.reached.clear();
        self.reached.resize(arm_count, false);
        self.arm_patterns.clear();
        self.named = None;
        self.rows_visited = 0;
        self.missing = None;
    }

    fn column_push(&mut self, column: Column) -> u32 {
        self.columns.push(column);
        self.columns.len() as u32 - 1
    }

    fn lengths(&self) -> Lengths {
        Lengths {
            columns: self.columns.len(),
            tests: self.tests.len(),
            rows: self.rows.len(),
            chosen: self.chosen.len(),
        }
    }

    fn cut_back(&mut self, lengths: Lengths) {
        self.columns.truncate(lengths.columns);
        self.tests.truncate(lengths.tests);
        self.rows.truncate(lengths.rows);
        self.chosen.truncate(lengths.chosen);
    }

    /// Whether the row tests the column. A row's first test is of the first column it tests.
    fn row_tests(&self, row: Row, column: u32) -> bool {
        row.first_test != NONE && self.tests[row.first_test as usize].column == column
    }

    /// Drops the rows from `start` on that decide nothing more, and marks the arms reached. `true` when a row takes
    /// every value that is left, so that there is nothing more to ask.
    fn rows_narrow(&mut self, start: usize) -> bool {
        let mut kept = start;
        for index in start..self.rows.len() {
            let row = self.rows[index];
            let takes_all = row.first_test == NONE;
            if row.guarded && self.reached[row.arm as usize] {
                continue;
            }
            if takes_all && kept == start {
                self.reached[row.arm as usize] = true;
                if row.guarded {
                    continue;
                }
                self.rows.truncate(start);
                return true;
            }
            self.rows[kept] = row;
            kept += 1;
            // No value passes it to the rows after it.
            if takes_all && !row.guarded {
                break;
            }
        }
        self.rows.truncate(kept);
        false
    }

    /// Whether a value of the question's column counts: of an open enum only those a pattern names do, and after them
    /// one that none names.
    fn value_counts(&self, question: &Question, value: u128) -> bool {
        let Matched::Enum(enumeration) = &question.matched else { return true };
        let Some(named) = enumeration.signature.values.get(value as usize) else { return true };
        let is_named = |names: &NamedValues| names.contains(&(question.written.index(), named.bits));
        !enumeration.signature.open || self.named.as_ref().is_some_and(is_named)
    }

    /// The rows that want `value`, the next of the question's, as a range of `wanting`, and moves past them.
    fn rows_wanting(&self, question: &mut Question, value: u128) -> [u32; 2] {
        let start = question.next_wanting;
        let waiting = &self.wanting[start as usize..question.wanting[1] as usize];
        question.next_wanting += waiting.iter().take_while(|wanting| wanting.value == value).count() as u32;
        [start, question.next_wanting]
    }

    /// The first column from `column` on that a row from `start` on tests, the ones before it chosen as any value.
    fn tested_column(&mut self, mut column: u32, start: usize) -> u32 {
        while !self.rows[start..].iter().any(|&row| self.row_tests(row, column)) {
            self.chosen.push(None);
            column = self.columns[column as usize].next;
        }
        column
    }
}

/// An integer's bits, so ordered that the values ascend: a signed one's sign bit is flipped. It is its own inverse.
fn integer_ordered(scalar: Scalar, bits: u128) -> u128 {
    if scalar.is_signed() { bits ^ 1 << (scalar.bits() - 1) } else { bits }
}

fn integer_text(scalar: Scalar, ordered: u128) -> String {
    let bits = integer_ordered(scalar, ordered);
    let is_negative = scalar.is_signed() && bits >> (scalar.bits() - 1) == 1;
    let mask = u128::MAX >> (128 - scalar.bits());
    let value = if is_negative { Integer::negative(bits.wrapping_neg() & mask) } else { Integer::positive(bits) };
    value.to_string()
}

/// The smallest value that `wanting`, ascending, does not name, `None` when it names every one.
fn integer_unnamed(scalar: Scalar, wanting: &[Wanting]) -> Option<u128> {
    let mut smallest: u128 = 0;
    for named in wanting {
        if named.value > smallest {
            break;
        }
        if named.value == u128::MAX >> (128 - scalar.bits()) {
            return None;
        }
        smallest = named.value + 1;
    }
    Some(smallest)
}

impl BodyChecker<'_> {
    /// Judges the arms of a `switch` over a value of type `scrutinee`.
    pub(super) fn arms_judge(&mut self, arms: &[Arm], scrutinee: Type) -> Judgement {
        let mut coverage = std::mem::take(&mut self.coverage);
        coverage.clear(arms.len());
        let is_behind_pointer = scrutinee.is_pointer(self.db);
        let column = coverage.column_push(Column { written: scrutinee, is_behind_pointer, next: NONE });
        for (index, arm) in arms.iter().enumerate() {
            let guarded = arm.guards[0] != arm.guards[1];
            coverage.arm_patterns.push(arm.patterns);
            for pattern in arm.patterns[0]..arm.patterns[1] {
                let first_test = self.test_push(&mut coverage, pattern, column, NONE);
                coverage.rows.push(Row { arm: index as u32, guarded, first_test, source: NONE });
            }
        }
        let is_judged = self.type_is_empty(scrutinee) || self.values_follow(&mut coverage, column);
        let judgement = if is_judged {
            Judgement::Judged { reached: std::mem::take(&mut coverage.reached), missing: coverage.missing.take() }
        } else {
            Judgement::OverBudget
        };
        self.coverage = coverage;
        judgement
    }

    /// Whether a pattern matches every value of `written`.
    pub(super) fn pattern_takes_all(&mut self, pattern: u32, written: Type) -> bool {
        let arm = Arm { patterns: [pattern, pattern + 1], guards: [0, 0], block: 0 };
        matches!(self.arms_judge(&[arm], written), Judgement::Judged { missing: None, .. })
    }

    /// Whether no value of the type can be built, R-215.
    fn type_is_empty(&self, written: Type) -> bool {
        type_layout(self.db, written).kind == LayoutKind::Never
    }

    /// Whether the type is a pointer to one no value of which can be built.
    fn points_to_empty(&self, written: Type) -> bool {
        written.pointee(self.db).is_some_and(|(pointee, _)| self.type_is_empty(pointee))
    }

    /// Follows every value of the scrutinee, in `column`, through the rows; `false` once they are over budget.
    fn values_follow(&mut self, coverage: &mut Coverage, column: u32) -> bool {
        if coverage.rows_narrow(0) {
            return true;
        }
        let is_optional = self.points_to_empty(coverage.columns[column as usize].written);
        self.rows_follow(coverage, column, 0, is_optional);
        while let Some(question) = coverage.questions.pop() {
            self.answer_next(coverage, question);
            if coverage.rows_visited > ROWS_MAX {
                return false;
            }
        }
        true
    }

    /// Asks for the first column, from `column` on, that one of the narrowed rows from `start` on tests. Without such a
    /// row the values chosen are missing from the arms, unless they are optional.
    fn rows_follow(&mut self, coverage: &mut Coverage, column: u32, start: usize, is_optional: bool) {
        if coverage.rows.len() > start {
            let tested = coverage.tested_column(column, start);
            self.question_open(coverage, tested, start, is_optional);
        } else if !is_optional && coverage.missing.is_none() {
            coverage.missing = Some(self.missing_name(coverage));
        }
    }

    /// Asks which value stands in `column`, for the rows from `start` on.
    fn question_open(&mut self, coverage: &mut Coverage, column: u32, start: usize, is_optional: bool) {
        let written = coverage.columns[column as usize].written;
        let matched = self.matched(written);
        let wanting_start = coverage.wanting.len();
        let indifferent_start = coverage.indifferent.len();
        for index in start..coverage.rows.len() {
            let row = coverage.rows[index];
            if coverage.row_tests(row, column) {
                let value = self.value_wanted(coverage.tests[row.first_test as usize].pattern, &matched);
                coverage.wanting.push(Wanting { value, row: index as u32 });
            } else {
                coverage.indifferent.push(index as u32);
            }
        }
        coverage.wanting[wanting_start..].sort_unstable();
        let unnamed = match matched {
            Matched::Integer(scalar) => integer_unnamed(scalar, &coverage.wanting[wanting_start..]),
            // Its cases count up from 0, so the index after the last is a text that none of them names.
            Matched::Text => integer_unnamed(Scalar::U32, &coverage.wanting[wanting_start..]),
            _ => None,
        };
        if matches!(&matched, Matched::Enum(enumeration) if enumeration.signature.open) && coverage.named.is_none() {
            coverage.named = Some(self.values_named(&coverage.arm_patterns));
        }
        coverage.questions.push(Question {
            column,
            written: self.value_type(written),
            is_optional: is_optional || self.points_to_empty(written),
            matched,
            wanting: [wanting_start as u32, coverage.wanting.len() as u32],
            next_wanting: wanting_start as u32,
            indifferent: [indifferent_start as u32, coverage.indifferent.len() as u32],
            unnamed,
            next_value: 0,
            indifferent_followed: false,
            indifferent_optional_followed: false,
            lengths: coverage.lengths(),
        });
    }

    /// Follows the next value of the question's column and leaves the question open, or closes it after the last.
    fn answer_next(&mut self, coverage: &mut Coverage, mut question: Question) {
        coverage.cut_back(question.lengths);
        let Some(Followed { value, is_optional }) = self.value_next(coverage, &mut question) else {
            coverage.wanting.truncate(question.wanting[0] as usize);
            coverage.indifferent.truncate(question.indifferent[0] as usize);
            return;
        };
        let wanting = coverage.rows_wanting(&mut question, value);
        let start = coverage.rows.len();
        coverage.chosen.push(Some(value));
        let inside = self.columns_inside(coverage, &question, value);
        self.rows_taking(coverage, &question, wanting, inside);
        coverage.rows_visited += 1 + (coverage.rows.len() - start) as u64;
        let is_covered = coverage.rows_narrow(start);
        let is_indifferent = !coverage.rows[start..]
            .iter()
            .any(|row| coverage.row_tests(coverage.rows[row.source as usize], question.column));
        let followed =
            if is_optional { &mut question.indifferent_optional_followed } else { &mut question.indifferent_followed };
        let is_known = !is_covered && is_indifferent && *followed;
        *followed |= !is_covered && is_indifferent;
        coverage.questions.push(question);
        if !is_covered && !is_known {
            self.rows_follow(coverage, inside, start, is_optional);
        }
    }

    /// The next value to follow, in R-046's order. A value no row names is passed over once another like it was
    /// followed.
    fn value_next(&self, coverage: &Coverage, question: &mut Question) -> Option<Followed> {
        let is_optional = question.is_optional;
        let named = (question.next_wanting < question.wanting[1])
            .then(|| coverage.wanting[question.next_wanting as usize].value);
        if matches!(question.matched, Matched::Integer(_) | Matched::Text) {
            if let Some(unnamed) = question.unnamed
                && named.is_none_or(|named| unnamed < named)
            {
                question.unnamed = None;
                return Some(Followed { value: unnamed, is_optional });
            }
            return named.map(|value| Followed { value, is_optional });
        }
        while question.next_value < question.matched.value_count() {
            let value = question.next_value;
            question.next_value += 1;
            let is_named = named == Some(value);
            if !is_named && !coverage.value_counts(question, value) {
                continue;
            }
            // Once a value of each kind was followed, an unnamed one costs no look at its payload.
            if !is_named && question.indifferent_followed && question.indifferent_optional_followed {
                continue;
            }
            let variant = question.matched.variants().get(value as usize);
            let is_empty = variant.is_some_and(|variant| variant_is_empty(self.db, variant));
            if is_empty && !coverage.columns[question.column as usize].is_behind_pointer {
                if is_named {
                    coverage.rows_wanting(question, value);
                    return self.value_next(coverage, question);
                }
                continue;
            }
            let is_optional = is_optional || is_empty;
            let is_followed =
                if is_optional { question.indifferent_optional_followed } else { question.indifferent_followed };
            if is_named || !is_followed {
                return Some(Followed { value, is_optional });
            }
        }
        None
    }

    /// The first column once the question's one holds `value`: the payload's or the first part's, then those after it.
    fn columns_inside(&self, coverage: &mut Coverage, question: &Question, value: u128) -> u32 {
        let Column { is_behind_pointer, next: after, .. } = coverage.columns[question.column as usize];
        let mut column_push = |written: Type, next: u32| {
            let is_behind_pointer = is_behind_pointer || written.is_pointer(self.db);
            coverage.column_push(Column { written, is_behind_pointer, next })
        };
        match &question.matched {
            Matched::Union(variants) => match variants[value as usize].payload {
                Some(payload) => column_push(payload, after),
                None => after,
            },
            Matched::Tuple(parts) => {
                // From the last part to the first, so each column knows the one after it.
                parts.iter().rev().fold(after, |next, &part| column_push(part, next))
            }
            _ => after,
        }
    }

    /// Pushes the rows that take the value just chosen, in order: those in `wanting`, each with the tests inside its
    /// pattern before its others, and the indifferent ones.
    fn rows_taking(&self, coverage: &mut Coverage, question: &Question, wanting: [u32; 2], inside: u32) {
        let [mut next_wanting, wanting_end] = wanting;
        let [mut next_indifferent, indifferent_end] = question.indifferent;
        loop {
            let wanting_row = (next_wanting < wanting_end).then(|| coverage.wanting[next_wanting as usize].row);
            let indifferent_row =
                (next_indifferent < indifferent_end).then(|| coverage.indifferent[next_indifferent as usize]);
            let is_before_indifferent = |wanting| indifferent_row.is_none_or(|indifferent| wanting < indifferent);
            let is_wanting = wanting_row.is_some_and(is_before_indifferent);
            let Some(index) = (if is_wanting { wanting_row } else { indifferent_row }) else { return };
            let mut row = Row { source: index, ..coverage.rows[index as usize] };
            if is_wanting {
                next_wanting += 1;
                row.first_test = self.tests_inside(coverage, row.first_test, inside);
            } else {
                next_indifferent += 1;
            }
            coverage.rows.push(row);
        }
    }

    /// Replaces a test that passed by those of its payload, in the column `inside`, or of its parts, in the columns
    /// from `inside` on. Gives the row's first test then.
    fn tests_inside(&self, coverage: &mut Coverage, passed: u32, inside: u32) -> u32 {
        let Test { pattern, next, .. } = coverage.tests[passed as usize];
        match pattern {
            Pattern::Variant { payload: Some(payload), .. } => self.test_push(coverage, payload, inside, next),
            Pattern::Parts(parts) => {
                let count = parts[1] - parts[0];
                let mut first_test = next;
                for part in (0..count).rev() {
                    let pattern = self.body.list(parts)[part as usize];
                    // `columns_inside` pushed the last part's column first.
                    first_test = self.test_push(coverage, pattern, inside - part, first_test);
                }
                first_test
            }
            _ => next,
        }
    }

    /// Puts the test of a pattern before `next`; `next` itself for a pattern every value passes.
    fn test_push(&self, coverage: &mut Coverage, pattern: u32, column: u32, next: u32) -> u32 {
        match self.body.patterns[pattern as usize] {
            Pattern::Any | Pattern::Bind(_) | Pattern::Point(_) => next,
            // A pointer holds what it points to, and its column's type looks through it too.
            Pattern::Pointee(inner) | Pattern::Whole { pattern: inner, .. } => {
                self.test_push(coverage, inner, column, next)
            }
            pattern => {
                coverage.tests.push(Test { column, pattern, next });
                coverage.tests.len() as u32 - 1
            }
        }
    }

    /// The value a test wants of its column, a tuple's one being 0: its parts are what is told apart.
    fn value_wanted(&self, pattern: Pattern, matched: &Matched) -> u128 {
        let value = self.body.pattern_value(pattern).unwrap_or(0);
        match matched {
            Matched::Integer(scalar) => integer_ordered(*scalar, value),
            Matched::Enum(enumeration) => enumeration.index_of(value),
            _ => value,
        }
    }

    /// What the patterns over a type tell apart: for a pointer what it points to.
    fn value_type(&self, written: Type) -> Type {
        written.pointee(self.db).map_or(written, |(pointee, _)| pointee)
    }

    /// The enum values that patterns name, those inside others among them.
    fn values_named(&self, arm_patterns: &[[u32; 2]]) -> NamedValues {
        let mut waiting: Vec<u32> = arm_patterns.iter().flat_map(|&[start, end]| start..end).collect();
        let mut named = NamedValues::new();
        while let Some(pattern) = waiting.pop() {
            match self.body.patterns[pattern as usize] {
                Pattern::Integer(bits) => {
                    let written = self.body.pattern_types[pattern as usize];
                    named.insert((written.index(), self.body.integers[bits as usize]));
                }
                Pattern::Variant { payload: Some(inner), .. }
                | Pattern::Pointee(inner)
                | Pattern::Whole { pattern: inner, .. } => waiting.push(inner),
                Pattern::Parts(parts) => waiting.extend(self.body.list(parts)),
                _ => {}
            }
        }
        named
    }

    /// The value the open questions have chosen, which no arm takes.
    fn missing_name(&mut self, coverage: &mut Coverage) -> Missing {
        let written = self.value_type(coverage.columns[0].written);
        let named = coverage.named.get_or_insert_with(|| self.values_named(&coverage.arm_patterns));
        let mut missing = Missing { value: String::new(), case: String::new() };
        self.chosen_write(written, &mut coverage.chosen.iter().copied(), named, &mut missing);
        missing
    }

    /// Writes the value of a column, taking what was chosen for it and the columns inside it.
    fn chosen_write(
        &mut self,
        written: Type,
        chosen: &mut impl Iterator<Item = Option<u128>>,
        named: &NamedValues,
        missing: &mut Missing,
    ) {
        let Some(value) = chosen.next().flatten() else {
            value_first_write(self.db, written, named, &mut missing.value);
            missing.case.push('_');
            return;
        };
        match self.matched(written) {
            Matched::Integer(scalar) => {
                // An arm that takes the integers no arm names takes this one too, so where it is missing they are.
                missing.case.push('_');
                missing.value.push_str(&integer_text(scalar, value));
            }
            Matched::Union(variants) => {
                let variant = &variants[value as usize];
                let name = name_text(self.db, variant.name);
                missing.both_write(format_args!(".{name}"));
                if let Some(payload) = variant.payload {
                    missing.both_write(format_args!("("));
                    self.chosen_write(payload, chosen, named, missing);
                    missing.both_write(format_args!(")"));
                }
            }
            Matched::Tuple(parts) => {
                for (index, &part) in parts.iter().enumerate() {
                    missing.both_write(format_args!("{}", if index == 0 { "(" } else { ", " }));
                    self.chosen_write(part, chosen, named, missing);
                }
                missing.both_write(format_args!(")"));
            }
            Matched::Enum(enumeration) => match enumeration.signature.values.get(value as usize) {
                Some(value) => missing.both_write(format_args!(".{}", name_text(self.db, value.name))),
                None => missing.both_write(format_args!("_")),
            },
            Matched::Text => missing.both_write(format_args!("_")),
            Matched::Boolean => missing.both_write(format_args!("{}", value == 1)),
            Matched::Float | Matched::Unknown | Matched::Opaque => panic!("no pattern tests a value of this type"),
        }
    }
}

impl Missing {
    fn both_write(&mut self, text: std::fmt::Arguments<'_>) {
        for written in [&mut self.value, &mut self.case] {
            written.write_fmt(text).expect("writing to a string succeeds");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_unnamed_integer_ascends_from_the_smallest() {
        let unnamed = |scalar: Scalar, named: &[u128]| {
            let mut wanting: Vec<Wanting> =
                named.iter().map(|&bits| Wanting { value: integer_ordered(scalar, bits), row: 0 }).collect();
            wanting.sort_unstable();
            integer_unnamed(scalar, &wanting).map(|value| integer_text(scalar, value))
        };
        assert_eq!(unnamed(Scalar::U8, &[]).as_deref(), Some("0"));
        assert_eq!(unnamed(Scalar::U8, &[0, 1, 1, 3]).as_deref(), Some("2"));
        assert_eq!(unnamed(Scalar::S8, &[]).as_deref(), Some("-128"));
        assert_eq!(unnamed(Scalar::S8, &[0x80, 0x81]).as_deref(), Some("-126"));
        assert_eq!(unnamed(Scalar::U128, &[0]).as_deref(), Some("1"));
        assert_eq!(unnamed(Scalar::S128, &[1 << 127]).as_deref(), Some("-170141183460469231731687303715884105727"));
        let negatives: Vec<u128> = (0x80..=0xff).collect();
        assert_eq!(unnamed(Scalar::S8, &negatives).as_deref(), Some("0"));
        let every: Vec<u128> = (0..=0xff).collect();
        assert_eq!(unnamed(Scalar::U8, &every), None);
        assert_eq!(unnamed(Scalar::S8, &every), None);
    }
}
