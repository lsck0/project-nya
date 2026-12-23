//! Blocks and statements. The item "control flow" of P1a is this file's: `switch`, `loop`, and blocks that a `break`
//! leaves or whose value is used. A value joins the paths to it as a block argument when it is a scalar; an aggregate
//! is copied into one slot on each path and loaded where they join, since no aggregate crosses an edge.
//!
//! A block of the IR begins only when an edge enters it, so what no path reaches is never lowered, and a construct no
//! path leaves ends the path it stands on, R-060.
//!
//! A `defer` begins a cleanup scope, R-056, and each exit of its block lowers the deferred block once more, its own
//! expansion, so a deferred statement is evaluated where the exit is and no path carries a flag of which exit it takes.

use std::collections::BTreeSet;

use frontend::check::{Arm, DeferWhen, Guard, Pattern, Shape, Statement, Target};

use super::{Lowerer, ir_type};
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, CleanupScope, Label, Type, Value};

/// A block named ahead and whether an edge enters it yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Entry {
    label: Label,
    entered: bool,
    /// The `defer`s live in it, the first so many of those live where an edge to it is made.
    cleanups: usize,
}

/// A block that repeats over a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Counted {
    entry: Entry,
    pub(super) value: Value,
}

/// A live `defer`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Cleanup {
    scope: CleanupScope,
    block: u32,
    when: DeferWhen,
}

/// Where the paths out of a construct meet, with the value each hands on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Join {
    entry: Entry,
    /// The value's type, `void` for none.
    result: Type,
    /// The slot an aggregate is handed on in.
    slot: Option<Value>,
}

/// What a `break` and a `continue` of a target being lowered enter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Exit {
    join: Join,
    /// A loop's next iteration, `None` for a labelled block.
    again: Option<Entry>,
}

/// A scrutinee being matched: its value with its shape, and what tells its patterns apart, a union's tag or the value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Scrutinee {
    value: Value,
    shape: Shape,
    selector: Value,
    class: Class,
}

impl Lowerer<'_, '_> {
    /// The function's own block, the body's last, which returns nothing where control reaches its end.
    pub(super) fn body(&mut self) {
        let root = self.input.body.blocks.len().checked_sub(1);
        if let Some(root) = root {
            self.block_run(root as u32);
        }
        if !self.builder.is_terminated() {
            self.builder.return_value(None);
        }
    }

    /// A block where it stands and its value, `None` when control never reaches its end; the statements after one that
    /// ended the path never run and are not lowered.
    fn block_run(&mut self, block: u32) -> Option<Value> {
        let around = self.cleanups.len();
        let value = self.block_statements(block);
        let value = value.filter(|_| self.cleanups_run(around, None));
        self.cleanups.truncate(around);
        value
    }

    /// `block_run` up to the block's exit, its `defer`s still live.
    fn block_statements(&mut self, block: u32) -> Option<Value> {
        let input = self.input;
        let block = input.body.blocks[block as usize];
        for statement in &input.body.statements[block.statements[0] as usize..block.statements[1] as usize] {
            self.statement(*statement);
            if self.builder.is_terminated() {
                return None;
            }
        }
        block.value.map_or(Some(Value::NONE), |value| self.expression(value))
    }

    fn statement(&mut self, statement: Statement) {
        match statement {
            Statement::Let { local, value } => {
                if let Some(value) = self.expression(value) {
                    self.local_define(local, value);
                }
            }
            Statement::Expression(expression) => {
                self.expression(expression);
            }
            Statement::Assign { place, value } => {
                self.assign(place, value);
            }
            Statement::Return(None) => {
                if self.cleanups_run(0, None) {
                    self.builder.return_value(None);
                }
            }
            Statement::Return(Some(value)) => {
                if let Some(value) = self.expression(value)
                    && let Some(failed) = self.failure(value)
                    && self.cleanups_run(0, failed)
                {
                    self.builder.return_value((value != Value::NONE).then_some(value));
                }
            }
            Statement::Break { target, value } => {
                let value = value.map_or(Some(Value::NONE), |value| self.expression(value));
                if let Some(value) = value
                    && self.cleanups_run(self.exit(target).join.entry.cleanups, None)
                {
                    let mut exit = self.exit(target);
                    self.join_enter(&mut exit.join, value);
                    self.exits[target as usize] = Some(exit);
                }
            }
            Statement::Continue { target } => {
                let mut exit = self.exit(target);
                if !self.cleanups_run(exit.join.entry.cleanups, None) {
                    return;
                }
                let Some(again) = &mut exit.again else { panic!("the checker lets a `continue` name a loop alone") };
                self.jump(again);
                self.exits[target as usize] = Some(exit);
            }
            Statement::Defer { block, when } => {
                let scope = self.builder.cleanup_scope_begin();
                self.cleanups.push(Cleanup { scope, block, when });
                let mut after = self.entry();
                self.jump(&mut after);
                self.entry_begin(after, &[]);
            }
        }
    }

    // Deferred blocks.

    /// Runs the deferred blocks of the `defer`s live here past the first `around`, the last one first, on the path that
    /// leaves them, `failed` whether it returns a failure where one of them asks; `false` when one ended the path. They
    /// stay live for the other paths.
    fn cleanups_run(&mut self, around: usize, failed: Option<Value>) -> bool {
        let live = self.cleanups.clone();
        while self.cleanups.len() > around && !self.builder.is_terminated() {
            let Some(cleanup) = self.cleanups.pop() else { break };
            let label = self.builder.label();
            self.builder.jump(label.block(), &[]);
            self.builder.cleanup_begin(cleanup.scope, label, &[]);
            let asked = failed.filter(|_| cleanup.when != DeferWhen::Always);
            let Some(failed) = asked else {
                // No failure leaves the block here, so a `defer(.error)` has nothing to do.
                if cleanup.when != DeferWhen::Error {
                    self.deferred_run(cleanup.block);
                }
                continue;
            };
            let (mut runs, mut after) = (self.entry(), self.entry());
            let (run, skip) = ((Self::enter(&mut runs), &[][..]), (Self::enter(&mut after), &[][..]));
            let (then, otherwise) = if cleanup.when == DeferWhen::Error { (run, skip) } else { (skip, run) };
            self.builder.branch(failed, then, otherwise);
            self.entry_begin(runs, &[]);
            self.deferred_run(cleanup.block);
            if !self.builder.is_terminated() {
                self.jump(&mut after);
            }
            self.entry_begin(after, &[]);
        }
        self.cleanups = live;
        !self.builder.is_terminated()
    }

    fn deferred_run(&mut self, block: u32) {
        self.rows_again(|lowerer| {
            lowerer.block_run(block);
        });
    }

    /// Lowers rows that are lowered once more at every exit, whose places are computed anew each time.
    fn rows_again<T>(&mut self, lower: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.places_computed.len();
        let lowered = lower(self);
        for place in self.places_computed.drain(before..) {
            self.places[place as usize] = None;
        }
        lowered
    }

    /// Whether a returned value is a failure, as a `b1`, asked before any deferred block runs and only where a live one
    /// asks it, R-056; `None` when asking ended the path.
    fn failure(&mut self, value: Value) -> Option<Option<Value>> {
        let asks = self.cleanups.iter().any(|cleanup| cleanup.when != DeferWhen::Always);
        let Some(failure) = self.input.body.failure.filter(|_| asks) else { return Some(None) };
        self.rows_again(|lowerer| {
            lowerer.local_define(failure.local, value);
            let failed = lowerer.expression(failure.value)?;
            Some(Some(lowerer.truth(failed)))
        })
    }

    fn exit(&self, target: u32) -> Exit {
        self.exits[target as usize].expect("a `break` or `continue` stands inside its target")
    }

    // Edges and joins.

    fn entry(&mut self) -> Entry {
        Entry { label: self.builder.label(), entered: false, cleanups: self.cleanups.len() }
    }

    /// Begins a block that repeats over a number, `first` the first time.
    pub(super) fn count_begin(&mut self, first: Value) -> Counted {
        let entry = self.entry();
        self.builder.jump(entry.label.block(), &[first]);
        self.entry_begin(entry, &[Type::class(Class::U64)]);
        Counted { entry, value: self.builder.argument(0) }
    }

    /// Repeats the block over `next` while `more` holds, and goes on after it.
    pub(super) fn count_end(&mut self, counted: Counted, more: Value, next: Value) {
        let after = self.entry();
        self.builder.branch(more, (counted.entry.label.block(), &[next]), (after.label.block(), &[]));
        self.entry_begin(after, &[]);
    }

    /// Begins an entry's block, which lies in the innermost scope of the `defer`s live in it.
    fn entry_begin(&mut self, entry: Entry, arguments: &[Type]) {
        let innermost = self.cleanups[..entry.cleanups].last().map(|cleanup| cleanup.scope);
        self.builder.cleanup_scope_set(innermost);
        self.builder.label_begin(entry.label, arguments);
    }

    /// The block word of an edge into `entry`.
    fn enter(entry: &mut Entry) -> u32 {
        entry.entered = true;
        entry.label.block()
    }

    fn jump(&mut self, entry: &mut Entry) {
        self.builder.jump(Self::enter(entry), &[]);
    }

    fn join_open(&mut self, shape: Shape) -> Join {
        let result = ir_type(shape);
        let slot = result.as_layout().map(|_| self.builder.local(result));
        Join { entry: self.entry(), result, slot }
    }

    /// Ends the path being lowered at the join, handing `value` on where the join takes one.
    fn join_enter(&mut self, join: &mut Join, value: Value) {
        if let Some(slot) = join.slot {
            self.builder.copy(join.result, slot, value);
        }
        let block = Self::enter(&mut join.entry);
        let arguments = [value];
        let is_scalar = join.slot.is_none() && !join.result.is_void();
        self.builder.jump(block, if is_scalar { &arguments } else { &[] });
    }

    /// Goes on where the paths meet, with the value they handed on; `None` when no path reached the join.
    fn join_close(&mut self, join: Join) -> Option<Value> {
        if !join.entry.entered {
            return None;
        }
        let is_scalar = join.slot.is_none() && !join.result.is_void();
        self.entry_begin(join.entry, if is_scalar { std::slice::from_ref(&join.result) } else { &[] });
        Some(match join.slot {
            Some(slot) => self.builder.load(join.result, slot),
            None if is_scalar => self.builder.argument(0),
            None => Value::NONE,
        })
    }

    // Blocks and loops.

    /// A block used as an expression: its statements where it stands, then its value, joined with those of the
    /// `break`s that name it, R-284.
    pub(super) fn block_value(&mut self, shape: Shape, block: u32, target: Option<u32>) -> Option<Value> {
        let Some(target) = target else { return self.block_run(block) };
        let join = self.join_open(shape);
        self.exits[target as usize] = Some(Exit { join, again: None });
        let value = self.block_run(block);
        let mut join = self.exit(target).join;
        if let Some(value) = value {
            self.join_enter(&mut join, value);
        }
        self.join_close(join)
    }

    /// A `loop`, whose `limit iterations` counts the back edges down and traps at the copy's byte `site` on the one past
    /// its bound, a `continue`'s among them, R-067.
    pub(super) fn repeat(&mut self, block: u32, target: u32, site: u32) -> Option<Value> {
        let count = Type::class(Class::U64);
        let remaining = match self.input.body.targets[target as usize] {
            Target::Loop { limit: Some(limit) } => {
                let limit = self.expression(limit)?;
                let slot = self.builder.local(count);
                self.builder.store(count, slot, limit);
                Some(slot)
            }
            Target::Loop { limit: None } => None,
            Target::Block => panic!("a loop's target is a block's"),
        };
        let join = self.join_open(Shape::Void);
        let mut head = self.entry();
        self.jump(&mut head);
        self.entry_begin(head, &[]);
        let again = if remaining.is_some() { self.entry() } else { head };
        self.exits[target as usize] = Some(Exit { join, again: Some(again) });
        let ends = self.block_run(block);
        let exit = self.exit(target);
        let Some(mut again) = exit.again else { panic!("a loop repeats") };
        if ends.is_some() {
            self.jump(&mut again);
        }
        if let Some(remaining) = remaining.filter(|_| again.entered) {
            self.entry_begin(again, &[]);
            let left = self.builder.load(count, remaining);
            let zero = self.builder.integer(Class::U64, 0);
            let holds = self.builder.compare(Opcode::NotEqual, left, zero);
            let outer = self.builder.site_set(site);
            self.builder.check(holds, TrapKind::Limit, None);
            self.builder.site_set(outer);
            let one = self.builder.integer(Class::U64, 1);
            let left = self.builder.binary(Opcode::SubtractWrap, count, left, one);
            self.builder.store(count, remaining, left);
            self.jump(&mut head);
        }
        self.join_close(exit.join)
    }

    // Switches.

    /// A `switch` over its scrutinee's arms, tried in order: each run of arms up to one with a guard is one `switch` of
    /// the IR, and what it leaves out, or the guard refuses, goes on at the arms after them, R-046, R-276. Each arm's
    /// block stands once. The checker holds that the arms take every value, so a value left at the end is one its type
    /// does not have, R-329, and traps.
    pub(super) fn switch(&mut self, shape: Shape, scrutinee: u32, arms: [u32; 2], site: u32) -> Option<Value> {
        let input = self.input;
        let value = self.expression(scrutinee)?;
        let scrutinee = self.scrutinee(value, input.shapes[scrutinee as usize]);
        let arms = &input.body.arms[arms[0] as usize..arms[1] as usize];
        let mut join = self.join_open(shape);
        let mut start = 0;
        loop {
            let mut cases: Vec<(u128, usize)> = Vec::new();
            let mut taken: BTreeSet<u128> = BTreeSet::new();
            let mut any = None;
            let mut end = start;
            while any.is_none() && end < arms.len() && (end == start || !Self::is_guarded(&arms[end - 1])) {
                for pattern in &input.body.patterns[arms[end].patterns[0] as usize..arms[end].patterns[1] as usize] {
                    match input.body.pattern_value(*pattern) {
                        Some(value) if taken.insert(value) => cases.push((value, end)),
                        Some(_) => {}
                        None => any = Some(end),
                    }
                }
                end += 1;
            }
            let mut entries: Vec<Entry> = (start..end).map(|_| self.entry()).collect();
            let mut rest = self.entry();
            let mut target = |arm: usize| Self::enter(&mut entries[arm - start]);
            let cases: Vec<(u128, u32)> = cases.into_iter().map(|(value, arm)| (value, target(arm))).collect();
            let default = any.map(target);
            self.dispatch(&scrutinee, &cases, default, &mut rest);
            for (arm, entry) in arms[start..end].iter().zip(entries) {
                if entry.entered {
                    self.entry_begin(entry, &[]);
                    self.arm(arm, &scrutinee, &mut join, &mut rest);
                }
            }
            if !rest.entered {
                break;
            }
            self.entry_begin(rest, &[]);
            if end == arms.len() {
                let outer = self.builder.site_set(site);
                self.builder.trap(TrapKind::Tag, None);
                self.builder.site_set(outer);
                break;
            }
            start = end;
        }
        self.join_close(join)
    }

    fn is_guarded(arm: &Arm) -> bool {
        arm.guards[0] != arm.guards[1]
    }

    /// Ends the block at the arm of the scrutinee's value, or else at `default`, or without one at `rest`.
    fn dispatch(&mut self, scrutinee: &Scrutinee, cases: &[(u128, u32)], default: Option<u32>, rest: &mut Entry) {
        // A `b8` is `false` or `true`, so it takes no third way.
        if scrutinee.class == Class::B8
            && let [(value, block)] = *cases
        {
            let other = default.unwrap_or_else(|| Self::enter(rest));
            let holds = self.truth(scrutinee.selector);
            let (then, otherwise) = if value == 0 { (other, block) } else { (block, other) };
            return self.builder.branch(holds, (then, &[]), (otherwise, &[]));
        }
        if scrutinee.class == Class::B8
            && let [(first, first_block), (_, second_block)] = *cases
        {
            let holds = self.truth(scrutinee.selector);
            let (then, otherwise) = if first == 0 { (second_block, first_block) } else { (first_block, second_block) };
            return self.builder.branch(holds, (then, &[]), (otherwise, &[]));
        }
        let default = default.unwrap_or_else(|| Self::enter(rest));
        if cases.is_empty() {
            return self.builder.jump(default, &[]);
        }
        let cases: Vec<(u128, u32, &[Value])> = cases.iter().map(|&(value, block)| (value, block, &[][..])).collect();
        self.builder.switch(scrutinee.selector, (default, &[]), &cases);
    }

    /// An arm's bindings, guard and block, whose value it hands to `join`; a guard that does not hold goes on at `rest`.
    fn arm(&mut self, arm: &Arm, scrutinee: &Scrutinee, join: &mut Join, rest: &mut Entry) {
        let input = self.input;
        // Patterns that bind one name bind one type, and every payload of a union lies at one offset.
        self.pattern_bind(input.body.patterns[arm.patterns[0] as usize], arm.binding, scrutinee);
        for guard in &input.body.guards[arm.guards[0] as usize..arm.guards[1] as usize] {
            let (holds, bound) = match *guard {
                Guard::Condition(condition) => {
                    let Some(condition) = self.expression(condition) else { return };
                    (Some(self.truth(condition)), None)
                }
                Guard::Let { value, pattern, binding } => {
                    let shape = input.shapes[value as usize];
                    let Some(value) = self.expression(value) else { return };
                    let matched = self.scrutinee(value, shape);
                    let holds = input.body.pattern_value(pattern).map(|value| {
                        let wanted = self.builder.integer(matched.class, value);
                        self.builder.compare(Opcode::Equal, matched.selector, wanted)
                    });
                    (holds, Some((pattern, binding, matched)))
                }
            };
            if let Some(holds) = holds {
                let mut then = self.entry();
                self.builder.branch(holds, (Self::enter(&mut then), &[]), (Self::enter(rest), &[]));
                self.entry_begin(then, &[]);
            }
            if let Some((pattern, binding, matched)) = bound {
                self.pattern_bind(pattern, binding, &matched);
            }
        }
        if let Some(value) = self.block_run(arm.block) {
            self.join_enter(join, value);
        }
    }

    /// Whether a `b8` is `true`, as a `b1`.
    fn truth(&mut self, value: Value) -> Value {
        if let Some(truth) = self.builder.widened_from(value) {
            return truth;
        }
        let zero = self.builder.integer(Class::B8, 0);
        self.builder.compare(Opcode::NotEqual, value, zero)
    }

    fn scrutinee(&mut self, value: Value, shape: Shape) -> Scrutinee {
        let (selector, class) = match shape {
            Shape::Aggregate(index) => {
                let layout = self.input.aggregates[index as usize];
                let (_, tag) = self.input.aggregate_parts(&layout)[0];
                let tag = ir_type(tag);
                let place = self.builder.field(ir_type(shape), value, 0);
                (self.builder.load(tag, place), tag.as_class())
            }
            _ => (value, ir_type(shape).as_class()),
        };
        let Some(class) = class else { panic!("a `switch` over a value without a scalar to tell it by") };
        Scrutinee { value, shape, selector, class }
    }

    /// Gives a pattern's local its value: the payload of a variant, which lies after the tag, else the scrutinee.
    fn pattern_bind(&mut self, pattern: Pattern, binding: Option<u32>, scrutinee: &Scrutinee) {
        let Some(local) = binding else { return };
        let bound = ir_type(self.input.locals[local as usize]);
        let value = match pattern {
            _ if bound.is_void() => Value::NONE,
            Pattern::Variant(index) => {
                let place = self.builder.field(ir_type(scrutinee.shape), scrutinee.value, index + 1);
                self.builder.load(bound, place)
            }
            _ => scrutinee.value,
        };
        self.local_define(local, value);
    }
}
