//! The arms of a `switch` over a compile time constant that never run, R-197; an `if` is a `switch` over `true` and
//! `false`. In: a checked body. Out: the body code is generated for, which names nothing that only such an arm names.
//!
//! 1. `condition_value` gives a scrutinee's value where it is a constant's, or an operator's or a `switch`'s over
//!    constants.
//! 2. `arms_taken` keeps the arms that value reaches, in a new range of `CheckedBody::arms`.
//! 3. `rows_reach` finds the rows the body still runs.
//! 4. `callees_keep` leaves the callees those rows name, so no code, data or instance is made for any other.
//!
//! The checker has checked every arm before, and the interpreter runs the whole body, whose dead arms it never enters:
//! `body_check` asks for no value of the constant branched on, so a constant may call the function that branches on it.

use std::sync::Arc;

use super::{Arm, Block, CheckedBody, Db, Expression, Failure, Guard, Pattern, Place, Statement, Target, Type};
use crate::database::{self as queries, Instance};
use crate::interpret::intrinsic_operate;
use crate::lang::Scalar;
use crate::layout::{LayoutKind, type_layout};

/// How deep a condition's operators may nest for its value to be found here. Past it both sides stay in the code.
const CONDITION_DEPTH_MAX: u32 = 64;

/// `live_body`'s body.
pub(crate) fn live_body_build(db: Db<'_>, checked: Arc<CheckedBody>) -> Arc<CheckedBody> {
    if !checked.is_clean() {
        return checked;
    }
    let mut switches = Vec::new();
    for (index, expression) in checked.expressions.iter().enumerate() {
        if let &Expression::Switch { scrutinee, arms } = expression
            && let Some(value) = condition_value(db, &checked, scrutinee, 0)
            && let Some(taken) = arms_taken(&checked, arms, value)
        {
            switches.push(DecidedSwitch { expression: index, scrutinee, taken });
        }
    }
    if switches.is_empty() {
        return checked;
    }
    let mut body = Arc::unwrap_or_clone(checked);
    for switch in switches {
        switch_decide(&mut body, switch);
    }
    let reached = rows_reach(&body);
    callees_keep(&mut body, &reached);
    Arc::new(body)
}

// ----------------------------------------------------------------------------------------------- the constants' values

/// The bits of an expression of a scalar type that only constants decide.
fn condition_value(db: Db<'_>, body: &CheckedBody, expression: u32, depth: u32) -> Option<u128> {
    let index = expression as usize;
    if depth > CONDITION_DEPTH_MAX || body.types[index] != body.converted[index] {
        return None;
    }
    match body.expressions[index] {
        Expression::Boolean(truth) => Some(u128::from(truth)),
        Expression::Integer(bits) => Some(body.integers[bits as usize]),
        Expression::Recast(value) => condition_value(db, body, value, depth + 1),
        Expression::Read(place) => constant_read(db, body, place, body.types[index]),
        Expression::Intrinsic { intrinsic, arguments } => {
            let &[left, right] = &body.arguments[arguments[0] as usize..arguments[1] as usize] else { return None };
            if scalar_of(db, body.types[left as usize]) != Some(intrinsic.operand) {
                return None;
            }
            let left = condition_value(db, body, left, depth + 1)?;
            let right = condition_value(db, body, right, depth + 1)?;
            intrinsic_operate(intrinsic, left, right)
        }
        Expression::Switch { scrutinee, arms } => {
            let value = condition_value(db, body, scrutinee, depth + 1)?;
            let taken = arms_taken(body, arms, value)?;
            if !taken.guarded.is_empty() {
                return None;
            }
            block_value(db, body, body.blocks[taken.certain.block as usize], depth)
        }
        Expression::Block { block, target: None } => block_value(db, body, body.blocks[block as usize], depth),
        _ => None,
    }
}

fn block_value(db: Db<'_>, body: &CheckedBody, block: Block, depth: u32) -> Option<u128> {
    if block.statements[0] != block.statements[1] {
        return None;
    }
    condition_value(db, body, block.value?, depth + 1)
}

/// The scalar that a value is one of, an enum's being its integer; `None` for any other type.
fn scalar_of(db: Db<'_>, written: Type) -> Option<Scalar> {
    written.as_scalar().or_else(|| match type_layout(db, written).kind {
        LayoutKind::Scalar(scalar) => Some(scalar),
        _ => None,
    })
}

/// What a constant holds at a place in it. `None` for one without a value, whose own error is its report.
fn constant_read(db: Db<'_>, body: &CheckedBody, place: u32, written: Type) -> Option<u128> {
    let scalar = scalar_of(db, written)?;
    let mut offset = 0;
    let mut place = place as usize;
    let constant = loop {
        match body.places[place] {
            Place::Constant(bits) if offset == 0 => return Some(body.integers[bits as usize]),
            Place::Named(callee) => break body.callees[callee as usize],
            Place::Field { place: outer, index } => {
                place = outer as usize;
                let layout = type_layout(db, body.place_types[place]);
                let LayoutKind::Struct { offsets } = &layout.kind else { return None };
                offset += offsets[index as usize] as usize;
            }
            _ => return None,
        }
    };
    let evaluation = queries::constant_count_value(db, constant);
    let object = evaluation.outcome.as_ref().ok()?.objects().first()?;
    let end = offset + scalar.bytes() as usize;
    let bytes = object.bytes.get(offset..end)?;
    if !object.is_written(offset, end) {
        return None;
    }
    Some(bytes.iter().rev().fold(0, |bits, &byte| bits << 8 | u128::from(byte)))
}

// ----------------------------------------------------------------------------------------------------------- the arms

/// A `switch` whose scrutinee's value is known, and the arms that value may take.
struct DecidedSwitch {
    expression: usize,
    scrutinee: u32,
    taken: TakenArms,
}

/// The arms a value may take: those with a guard that it matches, and after them the one it takes for certain.
struct TakenArms {
    guarded: Vec<Arm>,
    certain: Arm,
    /// The pattern of the certain arm that the value matches.
    pattern: u32,
}

/// `None` where no arm is certain or a pattern is no scalar's.
fn arms_taken(body: &CheckedBody, arms: [u32; 2], value: u128) -> Option<TakenArms> {
    let mut guarded = Vec::new();
    for &arm in &body.arms[arms[0] as usize..arms[1] as usize] {
        let mut matching = None;
        for pattern in arm.patterns[0]..arm.patterns[1] {
            if scalar_matches(body, pattern, value)? && matching.is_none() {
                matching = Some(pattern);
            }
        }
        let Some(pattern) = matching else { continue };
        if arm.guards[0] == arm.guards[1] {
            return Some(TakenArms { guarded, certain: arm, pattern });
        }
        guarded.push(arm);
    }
    None
}

/// Whether a scalar's pattern matches `value`, `None` for any other pattern.
fn scalar_matches(body: &CheckedBody, pattern: u32, value: u128) -> Option<bool> {
    match body.patterns[pattern as usize] {
        Pattern::Any | Pattern::Bind(_) => Some(true),
        Pattern::Boolean(truth) => Some(u128::from(truth) == value),
        Pattern::Integer(bits) => Some(body.integers[bits as usize] == value),
        Pattern::Whole { pattern, .. } => scalar_matches(body, pattern, value),
        Pattern::Point(_) | Pattern::Variant { .. } | Pattern::Parts(_) | Pattern::Pointee(_) => None,
    }
}

/// The pattern that takes every value and binds what a scalar's pattern does.
fn any_value_pattern(body: &mut CheckedBody, pattern: u32) -> u32 {
    let row = match body.patterns[pattern as usize] {
        Pattern::Bind(_) => return pattern,
        Pattern::Whole { name, pattern } => Pattern::Whole { name, pattern: any_value_pattern(body, pattern) },
        Pattern::Any
        | Pattern::Boolean(_)
        | Pattern::Integer(_)
        | Pattern::Point(_)
        | Pattern::Variant { .. }
        | Pattern::Parts(_)
        | Pattern::Pointee(_) => Pattern::Any,
    };
    body.patterns.push(row);
    body.pattern_types.push(body.pattern_types[pattern as usize]);
    body.patterns.len() as u32 - 1
}

/// Leaves a `switch` the arms its value may take. The certain one takes any value, and gives it to the locals that its
/// pattern names.
fn switch_decide(body: &mut CheckedBody, switch: DecidedSwitch) {
    let TakenArms { guarded, certain, pattern } = switch.taken;
    let any_value = any_value_pattern(body, pattern);
    let start = body.arms.len() as u32;
    body.arms.extend(guarded);
    body.arms.push(Arm { patterns: [any_value, any_value + 1], ..certain });
    let arms = [start, body.arms.len() as u32];
    body.expressions[switch.expression] = Expression::Switch { scrutinee: switch.scrutinee, arms };
}

// ----------------------------------------------------------------------------------------------------------- the rows

/// The rows a body runs, by their index.
struct ReachedRows {
    expressions: Vec<bool>,
    places: Vec<bool>,
}

#[derive(Clone, Copy)]
pub(super) enum Row {
    Expression(u32),
    Place(u32),
    Block(u32),
}
const _: () = assert!(size_of::<Row>() == 8);

/// Follows a body's rows, each expression and place once. The rows that wait are kept on the heap, so no depth uses the
/// stack.
pub(super) struct RowWalk<'body> {
    body: &'body CheckedBody,
    reached: ReachedRows,
    waiting: Vec<Row>,
}

impl<'body> RowWalk<'body> {
    pub(super) fn new(body: &'body CheckedBody) -> Self {
        let reached =
            ReachedRows { expressions: vec![false; body.expressions.len()], places: vec![false; body.places.len()] };
        Self { body, reached, waiting: Vec::new() }
    }

    /// Follows `rows` next, in place of those that still wait.
    pub(super) fn restart<Rows>(&mut self, rows: Rows)
    where
        Rows: Iterator<Item = Row>,
    {
        self.waiting.clear();
        self.waiting.extend(rows);
    }
}

impl Iterator for RowWalk<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        let body = self.body;
        while let Some(row) = self.waiting.pop() {
            match row {
                Row::Expression(index) => {
                    if std::mem::replace(&mut self.reached.expressions[index as usize], true) {
                        continue;
                    }
                    expression_follow(body, body.expressions[index as usize], &mut self.waiting);
                }
                Row::Place(index) => {
                    if std::mem::replace(&mut self.reached.places[index as usize], true) {
                        continue;
                    }
                    place_follow(body.places[index as usize], &mut self.waiting);
                }
                Row::Block(index) => block_follow(body, body.blocks[index as usize], &mut self.waiting),
            }
            return Some(row);
        }
        None
    }
}

/// The rows reached from the body's own block.
fn rows_reach(body: &CheckedBody) -> ReachedRows {
    let own_block = body.blocks.len().checked_sub(1).map(|last| Row::Block(last as u32));
    let failure = body.failure.map(|Failure { local: _, value }| Row::Expression(value));
    let mut walk = RowWalk::new(body);
    walk.restart(own_block.into_iter().chain(failure));
    walk.by_ref().for_each(drop);
    walk.reached
}

/// Every field is named, so one that is added does not compile until it is followed or left out here.
fn expression_follow(body: &CheckedBody, expression: Expression, waiting: &mut Vec<Row>) {
    let arguments = |range: [u32; 2]| &body.arguments[range[0] as usize..range[1] as usize];
    match expression {
        Expression::Error
        | Expression::Integer(_)
        | Expression::Float(_)
        | Expression::Boolean(_)
        | Expression::Text { start: _, end: _ }
        | Expression::EnumValues { backing: _, values: _ }
        | Expression::Bytes { start: _, end: _ }
        | Expression::Function(_)
        | Expression::Dangling
        | Expression::Zero
        | Expression::Trap { kind: _, start: _, end: _ } => {}
        Expression::Read(place) | Expression::Address(place) => waiting.push(Row::Place(place)),
        Expression::Struct { fields } => {
            let (fields, _) = arguments(fields).as_chunks();
            waiting.extend(fields.iter().map(|&[_index, value]| Row::Expression(value)));
        }
        Expression::Variant { index: _, payload } => waiting.extend(payload.map(Row::Expression)),
        Expression::Closure { callee: _, environment } => waiting.push(Row::Expression(environment)),
        Expression::CallValue { callee, arguments: range } => {
            waiting.push(Row::Expression(callee));
            waiting.extend(arguments(range).iter().copied().map(Row::Expression));
        }
        Expression::Call { callee: _, arguments: range }
        | Expression::Intrinsic { intrinsic: _, arguments: range }
        | Expression::BitSet { arguments: range }
        | Expression::Elements { elements: range }
        | Expression::Lanes { parts: range } => {
            waiting.extend(arguments(range).iter().copied().map(Row::Expression));
        }
        Expression::Element { pointer: first, index: second }
        | Expression::Bit { storage: first, index: second }
        | Expression::Product { left: first, right: second } => {
            waiting.extend([Row::Expression(first), Row::Expression(second)]);
        }
        // Neither count is a row: a lane's is the number itself, a fill's an index of `CheckedBody::integers`.
        Expression::LaneIndex { index: value, count: _ }
        | Expression::Fill { value, count: _ }
        | Expression::Recast(value)
        | Expression::FromC(value) => {
            waiting.push(Row::Expression(value));
        }
        Expression::Switch { scrutinee, arms } => {
            waiting.push(Row::Expression(scrutinee));
            for &arm in &body.arms[arms[0] as usize..arms[1] as usize] {
                arm_follow(body, arm, waiting);
            }
        }
        Expression::Loop { block, target } => {
            if let Target::Loop { limit: Some(limit) } = body.targets[target as usize] {
                waiting.push(Row::Expression(limit));
            }
            waiting.push(Row::Block(block));
        }
        Expression::Block { block, target: _ } => waiting.push(Row::Block(block)),
    }
}

fn arm_follow(body: &CheckedBody, arm: Arm, waiting: &mut Vec<Row>) {
    let Arm { patterns: _, guards, block } = arm;
    for &guard in &body.guards[guards[0] as usize..guards[1] as usize] {
        let (Guard::Condition(value) | Guard::Let { value, pattern: _ }) = guard;
        waiting.push(Row::Expression(value));
    }
    waiting.push(Row::Block(block));
}

fn place_follow(place: Place, waiting: &mut Vec<Row>) {
    match place {
        Place::Local(_) | Place::Constant(_) | Place::Named(_) => {}
        Place::Pointee(expression) | Place::Value(expression) => waiting.push(Row::Expression(expression)),
        Place::Field { place, index: _ } | Place::Swizzle { place, lanes: _ } => waiting.push(Row::Place(place)),
        Place::Lane { place, index } => waiting.extend([Row::Place(place), Row::Expression(index)]),
    }
}

fn block_follow(body: &CheckedBody, block: Block, waiting: &mut Vec<Row>) {
    let Block { statements, value } = block;
    waiting.extend(value.map(Row::Expression));
    for &statement in &body.statements[statements[0] as usize..statements[1] as usize] {
        match statement {
            Statement::Let { local: _, value } | Statement::Expression(value) => waiting.push(Row::Expression(value)),
            Statement::Assign { place, value } => waiting.extend([Row::Place(place), Row::Expression(value)]),
            Statement::Return(value) | Statement::Break { target: _, value } => {
                waiting.extend(value.map(Row::Expression));
            }
            Statement::Continue { target: _ } => {}
            Statement::Defer { block, when: _ } => waiting.push(Row::Block(block)),
        }
    }
}

/// The index a row nothing reaches has for a callee that is not kept, past the end of any list.
const CALLEE_NONE: u32 = u32::MAX;

/// Leaves the callees that reached rows name, in their order. A row nothing reaches stays as it is, but its callee may
/// be `CALLEE_NONE`: were it run after all, the lowering would stop there and not take it for something else.
fn callees_keep(body: &mut CheckedBody, reached: &ReachedRows) {
    let mut is_kept = vec![false; body.callees.len()];
    for (expression, &is_reached) in body.expressions.iter().zip(&reached.expressions) {
        if let Expression::Call { callee, arguments: _ }
        | Expression::Closure { callee, environment: _ }
        | Expression::Function(callee) = *expression
            && is_reached
        {
            is_kept[callee as usize] = true;
        }
    }
    for (place, &is_reached) in body.places.iter().zip(&reached.places) {
        if let Place::Named(callee) = *place
            && is_reached
        {
            is_kept[callee as usize] = true;
        }
    }
    let mut kept: Vec<Instance> = Vec::new();
    let mut new_index = vec![CALLEE_NONE; body.callees.len()];
    for (index, &callee) in body.callees.iter().enumerate() {
        if is_kept[index] {
            new_index[index] = kept.len() as u32;
            kept.push(callee);
        }
    }
    body.callees = kept;
    for expression in &mut body.expressions {
        if let Expression::Call { callee, arguments: _ }
        | Expression::Closure { callee, environment: _ }
        | Expression::Function(callee) = expression
        {
            *callee = new_index[*callee as usize];
        }
    }
    for place in &mut body.places {
        if let Place::Named(callee) = place {
            *callee = new_index[*callee as usize];
        }
    }
}
