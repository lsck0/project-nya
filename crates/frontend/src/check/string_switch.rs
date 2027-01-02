//! A `switch` over a `String`, R-111, as one over an integer: the checker builds a hash table of its cases, and the
//! function of the `string_switch` item finds which case a text is in one lookup at run time.
//!
//! 1. `string_switch_open` holds the scrutinee in a local, which each name a pattern binds takes its value from.
//! 2. `string_pattern_read` turns a pattern into the index of its text among the cases, or into `_`.
//! 3. `string_names_guard` binds the names of a `case` before its guard is asked.
//! 4. `string_switch_close` writes `{ let text := scrutinee; switch string_case_find(text, cases, longest, table) }`.

use std::collections::BTreeMap;

use super::patterns::{BoundName, Names};
use super::uses::row_count;
use super::{Block, BodyChecker, Db, Expression, Guard, Pattern, SignatureKind, Statement, Type};
use crate::database::{self as queries, Declaration};
use crate::diagnostic::Code;
use crate::lang::{self, Scalar};
use crate::syntax::{NodeIndex, NodeKind};

/// The words of a slot of the table: a case's hash, where its bytes start and end, and its index.
const SLOT_WORDS: usize = 4;
/// The index in a free slot, and what the lookup gives for a text that is no case.
const CASE_NONE: u32 = u32::MAX;

/// The `switch` over a string being read: its scrutinee's local and the index of each case's text.
pub(super) struct StringSwitch {
    scrutinee: u32,
    local: u32,
    item: Declaration,
    cases: BTreeMap<Vec<u8>, u32>,
}

/// The cases as the lookup takes them: `text` holds the bytes of every case, one after another, and `words` the slots of
/// the table, `SLOT_WORDS` words each.
struct CaseTable {
    text: Vec<u8>,
    longest: usize,
    words: Vec<u32>,
}

impl CaseTable {
    /// The table of `cases`, at most half full, so that a search ends at a free slot soon.
    fn new(cases: &BTreeMap<Vec<u8>, u32>) -> Self {
        let slot_count = (2 * cases.len()).next_power_of_two();
        let mut table = Self { text: Vec::new(), longest: 0, words: vec![CASE_NONE; slot_count * SLOT_WORDS] };
        for (case, &index) in cases {
            let start = row_count(table.text.len());
            table.text.extend_from_slice(case);
            table.longest = table.longest.max(case.len());
            let hash = lang::string_case_hash(case);
            let mut slot = hash as usize & (slot_count - 1);
            while table.words[slot * SLOT_WORDS + SLOT_WORDS - 1] != CASE_NONE {
                slot = (slot + 1) & (slot_count - 1);
            }
            let words = [hash, start, row_count(table.text.len()), index];
            table.words[slot * SLOT_WORDS..][..SLOT_WORDS].copy_from_slice(&words);
        }
        table
    }
}

impl BodyChecker<'_> {
    /// The string `switch` over `scrutinee`, `None` where it is no `String` and no pointer to one.
    pub(super) fn string_switch_open(&mut self, node: NodeIndex, scrutinee: u32) -> Option<StringSwitch> {
        let written = self.type_of(scrutinee);
        if !self.is_string(self.text_type(written)) {
            return None;
        }
        let Some(item) = queries::language_item(self.db, "string_switch") else {
            let message = "a `switch` over a `String` looks its case up, and `language/core.nl` marks no \
                           `@lang(.string_switch)`";
            self.error(Code::LanguageItemInvalid, message.to_owned(), self.view.token_span(node), "over a string");
            return None;
        };
        let local = self.local_push(written, false);
        Some(StringSwitch { scrutinee, local, item, cases: BTreeMap::new() })
    }

    /// What a scrutinee's patterns match: for a pointer what it points to, R-212.
    pub(super) fn text_type(&self, scrutinee: Type) -> Type {
        scrutinee.pointee(self.db).map_or(scrutinee, |(pointee, _)| pointee)
    }

    pub(super) fn is_string(&self, written: Type) -> bool {
        written.as_named(self.db).is_some_and(|named| queries::language_item(self.db, "string") == Some(named))
    }

    /// A pattern of a `case` over a string: `_`, a name, a text or `name @ text`; `None` once a diagnostic refused it.
    pub(super) fn string_pattern_read(
        &mut self,
        node: NodeIndex,
        switch: &mut StringSwitch,
        names: &mut Names,
    ) -> Option<Pattern> {
        let kind = self.view.kind(node);
        if kind == NodeKind::Identifier && self.view.token_text(node) == "_" {
            return Some(Pattern::Any);
        }
        let scrutinee_type = self.body.locals[switch.local as usize].local_type;
        if kind == NodeKind::Identifier && !self.names_string_constant(node) {
            self.name_read(node, scrutinee_type, names, Pattern::Bind)?;
            return Some(Pattern::Any);
        }
        if kind == NodeKind::WholePattern {
            let name = self.view.slot(node, 0)?;
            let inside = self.view.slot(node, 1)?;
            let name = self.name_read(name, scrutinee_type, names, Pattern::Bind);
            let inside = self.string_pattern_read(inside, switch, names);
            return name.and(inside);
        }
        let is_value = matches!(
            self.view.kind(self.unwrapped(node)),
            NodeKind::String
                | NodeKind::Identifier
                | NodeKind::Member
                | NodeKind::Number
                | NodeKind::Character
                | NodeKind::Boolean
        );
        // A range, a call or a variant is one mistake, whatever its parts are.
        if !is_value {
            return self.text_pattern_refuse(node, names);
        }
        let start = self.body.expressions.len();
        let string = self.text_type(scrutinee_type);
        let ended_before = self.path_ended;
        let checked = self.expression_check(node, Some(string));
        self.path_ended = ended_before;
        let expression = self.body.expressions[checked as usize];
        if expression == Expression::Error {
            return None;
        }
        if self.reads_constant(checked) {
            // The interpreter gives such a constant its text, R-212.
            self.value_waits("P6");
            return None;
        }
        let Expression::Text { start: text_start, .. } = expression else {
            return self.text_pattern_refuse(node, names);
        };
        assert_eq!(checked as usize, start, "a text is one row, the last pushed");
        self.expression_take(checked);
        let bytes = self.body.text.split_off(text_start as usize);
        let next = row_count(switch.cases.len());
        let index = *switch.cases.entry(bytes).or_insert(next);
        Some(self.bits_matched(u128::from(index)))
    }

    fn text_pattern_refuse(&mut self, node: NodeIndex, names: &mut Names) -> Option<Pattern> {
        let message = "a pattern over a `String` is a string literal; compare any other value in a guard, \
                       `case value if value == ...`";
        self.pattern_error(node, message.to_owned(), self.view.span(node), "no string literal", names);
        None
    }

    /// Whether a name is a constant of a text, which a pattern matches by value instead of binding the name.
    fn names_string_constant(&self, node: NodeIndex) -> bool {
        let Some(constant) = self.constant_named_alone(node) else { return false };
        let signature = queries::declaration_signature(self.db, constant);
        if let SignatureKind::Constant(own) = signature.kind {
            return self.is_string(own);
        }
        matches!(signature.kind, SignatureKind::Text { .. })
    }

    /// The guard entries that give the names of a `case` the scrutinee, `let name := text`, before those it writes.
    pub(super) fn string_names_guard(&mut self, switch: &StringSwitch, bound: &[BoundName]) -> Vec<Guard> {
        let scrutinee_type = self.body.locals[switch.local as usize].local_type;
        let mut entries = Vec::with_capacity(bound.len());
        for name in bound {
            let entry = self.rows_unwritten(|checker| {
                let value = checker.local_read_push(switch.local);
                let pattern = checker.pattern_push(Pattern::Bind(name.local), scrutinee_type);
                Guard::Let { value, pattern }
            });
            entries.push(entry);
        }
        // `guard_check` pushes them with the entries that the `case` writes.
        self.rows_extra.guards += entries.len() as isize;
        entries
    }

    /// The whole expression around `switch_row`, the `switch` over the index that `string_case_scrutinee` gives.
    pub(super) fn string_switch_close(&mut self, switch: &StringSwitch, switch_row: u32) -> u32 {
        let written = self.type_of(switch_row);
        let outer = self.rows_unwritten(|checker| {
            let statement = row_count(checker.body.statements.len());
            checker.body.statements.push(Statement::Let { local: switch.local, value: switch.scrutinee });
            let block = row_count(checker.body.blocks.len());
            checker.body.blocks.push(Block { statements: [statement, statement + 1], value: Some(switch_row) });
            checker.push(Expression::Block { block, target: None }, written)
        });
        self.branches_hold(switch_row, outer);
        outer
    }

    /// The call that finds the index of the case a text is, over the table of the cases read.
    pub(super) fn string_case_scrutinee(&mut self, switch: &StringSwitch, node: NodeIndex) -> u32 {
        let table = CaseTable::new(&switch.cases);
        self.rows_unwritten(|checker| {
            let read = checker.local_read_push(switch.local);
            let string = checker.text_type(checker.type_of(read));
            checker.body.converted[read as usize] = string;
            let start = row_count(checker.body.text.len());
            checker.body.text.extend_from_slice(&table.text);
            let cases = checker.push(Expression::Text { start, end: row_count(checker.body.text.len()) }, string);
            let longest = checker.literal_push(table.longest as u128, Type::scalar(Scalar::U64));
            let start = row_count(checker.body.integers.len());
            checker.body.integers.extend(table.words.iter().map(|&word| u128::from(word)));
            let values = [start, row_count(checker.body.integers.len())];
            let slice = queries::language_item(checker.db, "slice");
            let slots = slice.map_or(Type::ERROR, |slice| words_slice_type(checker.db, slice));
            let slots = checker.push(Expression::EnumValues { backing: Scalar::U32, values }, slots);
            let site = checker.view.start(node);
            checker.operator_call(switch.item, &[read, cases, longest, slots], checker.view.token_span(node), site)
        })
    }
}

/// `Slice(*u32)`, the table's type, by the declaration of `Slice`.
pub(super) fn words_slice_type(db: Db<'_>, slice: Declaration) -> Type {
    Type::declared(db, slice, &[Type::scalar(Scalar::U32).pointer_to(db, false)])
}
