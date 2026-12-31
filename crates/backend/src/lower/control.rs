//! Blocks and the statements that leave them: `loop`, `defer`, and blocks that a `break` leaves or whose value is used.
//! `matching.rs` lowers `switch`. A value joins the paths to it as a block argument when it is a scalar; an aggregate
//! is copied into one slot on each path and loaded where they join, since no aggregate crosses an edge.
//!
//! A block of the IR begins only when an edge enters it, so what no path reaches is never lowered, and a construct no
//! path leaves ends the path it stands on, R-060.
//!
//! A `defer` begins a cleanup scope, R-056, and each exit of its block lowers the deferred block once more, its own
//! expansion, so a deferred statement is evaluated where the exit is and no path carries a flag of which exit it takes.
//!
//! Each construct notes the blocks it covers as a region, which the SPIR-V backend writes a shader's by, R-090.

use frontend::check::{DeferWhen, Expression, Shape, Statement, Target};
use frontend::lang::Scalar;
use frontend::layout::DEFER_ROWS_MAX;

use super::{Arithmetic, Lowerer, OpenRegion, RegionExit};
use crate::codegen_spirv::RegionKind;
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, CleanupScope, Label, Type, Value};

/// A block named ahead and whether an edge enters it yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Entry {
    label: Label,
    pub(super) entered: bool,
    /// The `defer`s live in it, the first so many of those live where an edge to it is made.
    cleanups: usize,
}

impl RegionExit {
    /// The exit of a region whose paths go on at `entry`, the next block to begin.
    pub(super) fn through(entry: &Entry) -> Self {
        if entry.entered { Self::NextBlock } else { Self::Nowhere }
    }
}

/// A block that repeats over a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Counted {
    entry: Entry,
    region: OpenRegion,
    pub(super) value: Value,
}

/// The rows the deferred blocks of a function lower to, an expansion inside another one counted once, bounded by
/// `DEFER_ROWS_MAX`: those of the expansions that `ended`, how many are `open` with the one inside another among them,
/// the instruction the outermost open one `began` at, and whether the rows passed the bound, `is_over`, so that the
/// expansions after that are left out.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct DeferredRows {
    ended: u32,
    open: u32,
    began: u32,
    pub(super) is_over: bool,
}

impl DeferredRows {
    /// The rows lowered for deferred blocks when the function has `instructions`.
    fn total(&self, instructions: u32) -> u64 {
        let open = if self.open > 0 { instructions - self.began } else { 0 };
        u64::from(self.ended) + u64::from(open)
    }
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
pub(super) struct Join {
    pub(super) entry: Entry,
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

impl Lowerer<'_, '_> {
    /// The function's own block, the body's last, which returns nothing where control reaches its end.
    pub(super) fn body(&mut self) {
        self.root_run();
        if !self.builder.is_terminated() {
            self.builder.return_value(None);
        }
    }

    /// Runs the function's own block, `None` when control never reaches its end.
    pub(super) fn root_run(&mut self) -> Option<Value> {
        let Some(root) = self.input.body.blocks.len().checked_sub(1) else { return Some(Value::NONE) };
        self.block_run(root as u32)
    }

    /// Ends the path with the function's value, `None` for none: a `return`, or in an inlined body the way to where its
    /// `return`s meet, none where the last statement is the one that returns.
    fn function_return(&mut self, value: Option<Value>) {
        let Some(call) = &mut self.inlined else { return self.builder.return_value(value) };
        let Some(mut join) = call.join else {
            call.returned = value;
            return;
        };
        self.join_enter(&mut join, value.unwrap_or(Value::NONE));
        if let Some(call) = &mut self.inlined {
            call.join = Some(join);
        }
    }

    /// The scope of the innermost `defer` live here, one around an inlined call among them.
    pub(super) fn cleanup_innermost(&self) -> Option<CleanupScope> {
        self.cleanup_within(self.cleanups.len())
    }

    /// The scope of the innermost of the first `live` `defer`s, or of the one around an inlined call.
    fn cleanup_within(&self, live: usize) -> Option<CleanupScope> {
        let own = self.cleanups[..live].last().map(|cleanup| cleanup.scope);
        own.or_else(|| self.inlined.and_then(|call| call.cleanup_scope))
    }

    /// A block where it stands and its value, `None` when control never reaches its end; the statements after one that
    /// ended the path never run and are not lowered. What its statements hold in slots lives until its exit, R-327, and
    /// what its value does as long as the statement around the block, R-185.
    pub(super) fn block_run(&mut self, block: u32) -> Option<Value> {
        let block = self.input.body.blocks[block as usize];
        let cleanups_around = self.cleanups.len();
        let slots_around = self.builder.slots_live_count();
        let reached_end = self.statements_run(block.statements);
        let slots_of_statements = slots_around..self.builder.slots_live_count();
        let value =
            if reached_end { block.value.map_or(Some(Value::NONE), |value| self.expression(value)) } else { None };
        let value = value.filter(|_| self.cleanups_run(cleanups_around, None));
        self.cleanups.truncate(cleanups_around);
        self.builder.lifetimes_end(slots_of_statements);
        value
    }

    /// Lowers a block's statements, its `defer`s still live after them; `false` when one ended the path.
    fn statements_run(&mut self, statements: [u32; 2]) -> bool {
        let input = self.input;
        for statement in &input.body.statements[statements[0] as usize..statements[1] as usize] {
            let slots_around = self.builder.slots_live_count();
            self.statement(*statement);
            // A name of the block may be a value a `let` made.
            if !matches!(statement, Statement::Let { .. }) {
                self.builder.lifetimes_end(slots_around..self.builder.slots_live_count());
            }
            if self.builder.is_terminated() {
                return false;
            }
        }
        true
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
                    self.function_return(None);
                }
            }
            Statement::Return(Some(value)) => {
                if self.self_tail_call(value) {
                    return;
                }
                if let Some(value) = self.expression(value)
                    && let Some(failed) = self.failure(value)
                    && self.cleanups_run(0, failed)
                {
                    self.function_return((value != Value::NONE).then_some(value));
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

    // ------------------------------------------------------------------------------------------------- deferred blocks

    /// Runs the deferred blocks of the `defer`s live here past the first `around`, the last one first, on the path that
    /// leaves them, `failed` whether it returns a failure where one of them asks; `false` when one ended the path. They
    /// stay live for the other paths.
    fn cleanups_run(&mut self, around: usize, failed: Option<Value>) -> bool {
        if self.cleanups.len() <= around {
            return !self.builder.is_terminated();
        }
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
            let region = self.region_open(RegionKind::If);
            self.builder.branch(failed, then, otherwise);
            self.entry_begin(runs, &[]);
            self.deferred_run(cleanup.block);
            if !self.builder.is_terminated() {
                self.jump(&mut after);
            }
            self.region_close(region, RegionExit::NextBlock);
            self.entry_begin(after, &[]);
        }
        self.cleanups = live;
        !self.builder.is_terminated()
    }

    /// Lowers a deferred block at one exit, R-056, unless the function's deferred blocks have lowered to
    /// `DEFER_ROWS_MAX` rows: then the block is left out and the function is an error, which is how nested `defer`s
    /// stop multiplying by their exits at each level.
    fn deferred_run(&mut self, block: u32) {
        let instructions = self.builder.instruction_count();
        if self.deferred.total(instructions) > DEFER_ROWS_MAX {
            self.deferred.is_over = true;
            return;
        }
        if self.deferred.open == 0 {
            self.deferred.began = instructions;
        }
        self.deferred.open += 1;
        self.rows_again(|lowerer| {
            lowerer.block_run(block);
        });
        self.deferred.open -= 1;
        if self.deferred.open == 0 {
            self.deferred.ended += self.builder.instruction_count() - self.deferred.began;
        }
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

    // ------------------------------------------------------------------------------------------------- edges and joins

    pub(super) fn entry(&mut self) -> Entry {
        Entry { label: self.builder.label(), entered: false, cleanups: self.cleanups.len() }
    }

    /// Begins a block that repeats over a number of `count_class`, `first` the first time.
    pub(super) fn count_begin(&mut self, first: Value) -> Counted {
        let entry = self.entry();
        self.builder.jump(entry.label.block(), &[first]);
        self.entry_begin(entry, &[Type::class(self.count_class())]);
        let region = self.region_open(RegionKind::Loop);
        Counted { entry, region, value: self.builder.argument(0) }
    }

    /// Repeats the block over `next` while `more` holds, and goes on after it.
    pub(super) fn count_end(&mut self, counted: Counted, more: Value, next: Value) {
        let after = self.entry();
        self.builder.branch(more, (counted.entry.label.block(), &[next]), (after.label.block(), &[]));
        self.region_close(counted.region, RegionExit::NextBlock);
        self.entry_begin(after, &[]);
    }

    /// Begins an entry's block, which lies in the innermost scope of the `defer`s live in it.
    pub(super) fn entry_begin(&mut self, entry: Entry, arguments: &[Type]) {
        let innermost = self.cleanup_within(entry.cleanups);
        self.builder.cleanup_scope_set(innermost);
        self.builder.label_begin(entry.label, arguments);
    }

    /// The block word of an edge into `entry`.
    pub(super) fn enter(entry: &mut Entry) -> u32 {
        entry.entered = true;
        entry.label.block()
    }

    pub(super) fn jump(&mut self, entry: &mut Entry) {
        self.builder.jump(Self::enter(entry), &[]);
    }

    pub(super) fn join_open(&mut self, shape: Shape) -> Join {
        let result = self.ir_type(shape);
        let slot = result.as_layout().map(|_| self.builder.local(result));
        Join { entry: self.entry(), result, slot }
    }

    /// Ends the path being lowered at the join, handing `value` on where the join takes one.
    pub(super) fn join_enter(&mut self, join: &mut Join, value: Value) {
        if let Some(slot) = join.slot {
            self.builder.copy(join.result, slot, value);
        }
        let block = Self::enter(&mut join.entry);
        let arguments = [value];
        let is_scalar = join.slot.is_none() && !join.result.is_void();
        self.builder.jump(block, if is_scalar { &arguments } else { &[] });
    }

    /// Goes on where the paths meet, with the value they handed on; `None` when no path reached the join.
    pub(super) fn join_close(&mut self, join: Join) -> Option<Value> {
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

    // ------------------------------------------------------------------------------------------------ blocks and loops

    /// A block used as an expression: its statements where it stands, then its value, joined with those of the
    /// `break`s that name it, R-284.
    pub(super) fn block_value(&mut self, shape: Shape, block: u32, target: Option<u32>) -> Option<Value> {
        let Some(target) = target else { return self.block_run(block) };
        let region = self.region_open(RegionKind::Block);
        let join = self.join_open(shape);
        self.exits[target as usize] = Some(Exit { join, again: None });
        let value = self.block_run(block);
        let mut join = self.exit(target).join;
        if let Some(value) = value {
            self.join_enter(&mut join, value);
        }
        self.region_close(region, RegionExit::through(&join.entry));
        self.join_close(join)
    }

    /// The class of a count: a shader's sizes have 32 bits, R-091.
    pub(super) fn count_class(&self) -> Class {
        match self.arithmetic {
            Arithmetic::Checked => Class::U64,
            Arithmetic::Wrapping => Class::U32,
        }
    }

    /// The bound of a loop as a count. The checker holds a shader's to 32 bits.
    fn loop_limit_count(&mut self, limit: u32) -> Option<Value> {
        if self.arithmetic == Arithmetic::Checked {
            return self.expression(limit);
        }
        if let Expression::Integer(bits) = self.input.body.expressions[limit as usize] {
            return Some(self.builder.integer(Class::U32, self.input.body.integers[bits as usize]));
        }
        let bound = self.value_before_conversion(limit)?;
        if self.input.shapes[limit as usize] == Shape::Scalar(Scalar::U32) {
            return Some(bound);
        }
        Some(self.widen(bound, Scalar::U32))
    }

    /// A `loop`, whose `limit iterations` counts the back edges down and traps at the copy's byte `site` on the one past
    /// its bound, a `continue`'s among them, R-067.
    pub(super) fn repeat(&mut self, block: u32, target: u32, site: u32) -> Option<Value> {
        let count_class = self.count_class();
        let count = Type::class(count_class);
        let remaining = match self.input.body.targets[target as usize] {
            Target::Loop { limit: Some(limit) } => {
                let limit = self.loop_limit_count(limit)?;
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
        let region = self.region_open(RegionKind::Loop);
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
            self.region_repeats_here(region);
            let left = self.builder.load(count, remaining);
            let zero = self.builder.integer(count_class, 0);
            let holds = self.builder.compare(Opcode::NotEqual, left, zero);
            let outer = self.builder.site_set(site);
            self.builder.check(holds, TrapKind::Limit, None);
            self.builder.site_set(outer);
            let one = self.builder.integer(count_class, 1);
            let left = self.builder.binary(Opcode::SubtractWrap, count, left, one);
            self.builder.store(count, remaining, left);
            self.jump(&mut head);
        }
        self.region_close(region, RegionExit::through(&exit.join.entry));
        self.join_close(exit.join)
    }

    /// Whether a `b8` is `true`, as a `b1`.
    pub(super) fn truth(&mut self, value: Value) -> Value {
        if let Some(truth) = self.builder.widened_from(value) {
            return truth;
        }
        let zero = self.builder.integer(Class::B8, 0);
        self.builder.compare(Opcode::NotEqual, value, zero)
    }
}
