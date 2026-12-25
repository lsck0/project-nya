//! The stack slots of a function, COMPILER_SPEC, LLVM: which bytes codegen keeps on the stack, and which of them share a
//! slot because no two are needed at once.
//!
//! `FrameScratch::shared` goes from an `IrFunction` to its slots:
//!
//! 1. `held_values_find` lists what the function holds on the stack, each value in a slot of its own.
//! 2. `Blocks::link` reads the edges into each block's predecessors and successors.
//! 3. `Uses::find` walks the instructions once and notes for each held value the instructions that read or write its
//!    bytes, and whether an address of it went where no operand shows what is done with it.
//! 4. `Occupying::ranges_find` gives each value the first and last instruction between which its slot may hold bytes
//!    that are needed: from the instruction that gives it to its last use, along every path back from a use to that
//!    instruction, loops included, and to where its lifetime ends, `IrFunction::lifetimes_start`, once its address went on.
//! 5. `SlotsAssign::slots_assign` takes the values by their first instruction and gives each a slot of its size and
//!    alignment that is free. A value copied whole from one that is needed no longer takes that one's slot, and the
//!    copy moves nothing. `SlotsAssign::slots_renumber` then numbers the slots in the order codegen asks for them.
//!
//! The lists of every step lie in the `FrameScratch`, which a worker keeps from one function to the next, the lists of
//! `u32` cut from one reserved list, so that the allocator is called when a function needs more than any before it,
//! never once for each function.
//!
//! A slot holds two values only where one ends before the other begins, so a path never reads a slot after another
//! value was written to it. The instructions are numbered in the order the blocks lie in, and the range of a value is
//! the hull of every instruction it is needed at; a value needed at two places of a loop is needed in between.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::opcode::Opcode;
use super::{Instruction, IrFunction, Operand, Value};

/// No value holds the place an instruction gives.
const NO_VALUE: u32 = u32::MAX;

/// The count as the `u32` every index of a function is.
fn index_of(count: usize) -> u32 {
    u32::try_from(count).expect("a function has fewer than 2^32 instructions, blocks and slots")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Slot {
    size: u64,
    align: u32,
}
const _: () = assert!(size_of::<Slot>() == 16);

/// A slot of a frame, by its index there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FrameSlot {
    pub index: u32,
    pub size: u64,
    pub align: u32,
}

/// What a slot holds: `Own` is the place of a `local`, or the bytes of the value the instruction gives, and
/// `Argument` what a call passes for its argument at that position.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Held {
    Own,
    Argument(u32),
}

/// A value held in a slot: the instruction that gives or passes it, which of what it holds, and the slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct HeldValue {
    instruction: u32,
    held: Held,
    slot: u32,
}
const _: () = assert!(size_of::<HeldValue>() == 16);

/// The slots of a function and which value each holds, the values by instruction and then by what of it is held.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Frame {
    slots: Vec<Slot>,
    values: Vec<HeldValue>,
}

/// The instructions from the first to the last at which a value is needed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Occupied {
    first_instruction: u32,
    last_instruction: u32,
}
const _: () = assert!(size_of::<Occupied>() == 8);

impl Frame {
    /// The slots with every value in one of its own, found in the thread's scratch.
    pub fn separate(function: &IrFunction) -> Self {
        let mut scratch = FrameScratch::take();
        let frame = scratch.separate(function, &function.aggregates_passed_without_copy());
        scratch.give_back();
        frame
    }

    /// The slots with values that are never needed at once in one, found in the thread's scratch.
    pub fn shared(function: &IrFunction) -> Self {
        let mut scratch = FrameScratch::take();
        let frame = scratch.shared(function, &function.aggregates_passed_without_copy());
        scratch.give_back();
        frame
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// The slot that holds what `held` says of `instruction`, `None` where that takes none.
    pub fn slot_of(&self, instruction: u32, held: Held) -> Option<FrameSlot> {
        let position = self.value_position(instruction, held)?;
        let index = self.values[position].slot;
        let Slot { size, align } = self.slots[index as usize];
        Some(FrameSlot { index, size, align })
    }

    /// The bytes the slots take one after another; `u64::MAX` for more than a `u64` counts.
    pub fn bytes(&self) -> u64 {
        self.slots.iter().fold(0, |end, slot| {
            let start = end.checked_next_multiple_of(u64::from(slot.align));
            start.and_then(|start| start.checked_add(slot.size)).unwrap_or(u64::MAX)
        })
    }

    fn value_position(&self, instruction: u32, held: Held) -> Option<usize> {
        let key = |value: &HeldValue| (value.instruction, value.held);
        self.values.binary_search_by_key(&(instruction, held), key).ok()
    }

    /// The value whose whole bytes the instruction `at` copies into `value`, the first to write it.
    fn value_copied_from(&self, function: &IrFunction, value: u32, copied_at: u32) -> Option<u32> {
        let given_by = self.values[value as usize];
        let copy = function.instruction(copied_at)?;
        let is_own = given_by.held == Held::Own;
        let loads_it = copy.opcode == Opcode::Load && given_by.instruction == copied_at;
        let copies_it = copy.opcode == Opcode::Copy && copy.operands[0] == given_by.instruction;
        let from = if loads_it && is_own {
            copy.operands[0]
        } else if copies_it && is_own {
            copy.operands[1]
        } else {
            return None;
        };
        let position = self.value_position(Value(from).as_instruction()?, Held::Own)?;
        Some(index_of(position))
    }
}

/// The sizes the words of a frame's finding are counted from: blocks, edges, instructions and held values.
#[derive(Clone, Copy)]
struct Counts {
    blocks: usize,
    edges: usize,
    instructions: usize,
    values: usize,
}

impl Counts {
    /// The counts of `function` and its `values`; `None` where a block lacks a terminator.
    fn in_function(function: &IrFunction, values: usize) -> Option<Self> {
        let mut edges = 0;
        for block in &function.blocks {
            let last = (block.instructions_start + block.instruction_count).checked_sub(1)?;
            function.edges_walk(function.instruction(last)?, |_| edges += 1)?;
        }
        Some(Self { blocks: function.blocks.len(), edges, instructions: function.instructions.len(), values })
    }

    /// The words of all eleven lists `Words::split` cuts, in the order it cuts them.
    fn words(self) -> usize {
        let Self { blocks, edges, instructions, values } = self;
        2 * (blocks + 1) + 2 * edges + instructions + 2 * blocks + 1 + 6 * values
    }
}

/// The four lists of the edges of the blocks, as `Blocks::link` fills them.
struct BlockLists<'words> {
    predecessor_starts: &'words mut [u32],
    predecessors: &'words mut [u32],
    successor_starts: &'words mut [u32],
    successors: &'words mut [u32],
}

/// The words of the lists a frame is found with, cut from one reserved list: each block's predecessors and successors
/// one after another and where they start, which value holds the result of each instruction, which value's address
/// went on, the stamp of each block and the blocks yet to walk, three lists of the values and the first and last
/// instruction at which each is needed.
struct Words<'words> {
    blocks: BlockLists<'words>,
    held_by: &'words mut [u32],
    is_escaped: &'words mut [u32],
    stamps: &'words mut [u32],
    pending: &'words mut [u32],
    order: &'words mut [u32],
    holders: &'words mut [u32],
    renumbered: &'words mut [u32],
    occupied: &'words mut [u32],
}

impl<'words> Words<'words> {
    /// Cuts `words`, `Counts::words` long, into the lists; each begins at zero.
    fn split(words: &'words mut [u32], counts: Counts) -> Self {
        let Counts { blocks, edges, instructions, values } = counts;
        let mut remaining = words;
        let mut cut = |count: usize| {
            let (cut, after) = std::mem::take(&mut remaining).split_at_mut(count);
            remaining = after;
            cut
        };
        let predecessor_starts = cut(blocks + 1);
        let successor_starts = cut(blocks + 1);
        let predecessors = cut(edges);
        let successors = cut(edges);
        let held_by = cut(instructions);
        let is_escaped = cut(values);
        let stamps = cut(blocks);
        let pending = cut(blocks + 1);
        let order = cut(values);
        let holders = cut(values);
        let renumbered = cut(values);
        let occupied = cut(2 * values);
        let blocks = BlockLists { predecessor_starts, predecessors, successor_starts, successors };
        Self { blocks, held_by, is_escaped, stamps, pending, order, holders, renumbered, occupied }
    }
}

/// The buffers that finding a frame works in, kept from one function to the next, and the frame the last function
/// left, whose buffers the next one takes over. The lists of `u32` lie in one, `words`.
#[derive(Default)]
pub struct FrameScratch {
    spare: Frame,
    words: Vec<u32>,
    uses: Vec<Use>,
    in_use: BinaryHeap<Reverse<SlotInUse>>,
    free: Vec<SlotFree>,
}

thread_local! {
    /// The scratch the thread's last user gave back, so that no function finds its frame in lists of its own.
    static FRAME_SCRATCH: std::cell::Cell<FrameScratch> = std::cell::Cell::new(FrameScratch::default());
}

impl FrameScratch {
    /// The thread's scratch, an empty one while another user holds it; `give_back` leaves it for the next.
    pub fn take() -> Self {
        FRAME_SCRATCH.take()
    }

    pub fn give_back(self) {
        FRAME_SCRATCH.set(self);
    }

    /// The bytes of the slots of `function` where values never needed at once share one, found in the thread's scratch
    /// without a list of the function's own; `passed_without_copy` is `IrFunction::aggregates_passed_without_copy`.
    pub fn shared_bytes(function: &IrFunction, passed_without_copy: &[u32]) -> u64 {
        let mut scratch = Self::take();
        let frame = scratch.shared(function, passed_without_copy);
        let bytes = frame.bytes();
        scratch.frame_return(frame);
        scratch.give_back();
        bytes
    }

    /// The slots of `function` with every value in one of its own; `passed_without_copy` is
    /// `IrFunction::aggregates_passed_without_copy`.
    pub fn separate(&mut self, function: &IrFunction, passed_without_copy: &[u32]) -> Frame {
        let mut frame = std::mem::take(&mut self.spare);
        // Every instruction gives at most one value and each argument passes at most one more.
        let held_most = function.instructions.len() + function.extra.len();
        frame.values.reserve(held_most);
        frame.slots.reserve(held_most);
        held_values_find(function, passed_without_copy, &mut frame);
        frame
    }

    /// The slots of `function` with values that are never needed at once in one.
    pub fn shared(&mut self, function: &IrFunction, passed_without_copy: &[u32]) -> Frame {
        let mut frame = self.separate(function, passed_without_copy);
        if frame.values.len() < 2 {
            return frame;
        }
        let Some(counts) = Counts::in_function(function, frame.values.len()) else { return frame };
        self.words.clear();
        self.words.resize(counts.words(), 0);
        // Every operand and every argument of an edge or a call is read once.
        self.uses.reserve(2 * counts.instructions + function.extra.len());
        self.in_use.reserve(counts.values);
        self.free.reserve(counts.values);
        frame.slots.reserve(counts.values);
        let words = Words::split(&mut self.words, counts);
        let Some(blocks) = Blocks::link(function, words.blocks) else {
            return frame;
        };
        let mut uses = Uses { uses: &mut self.uses, is_escaped: words.is_escaped, held_by: words.held_by };
        uses.find(function, &frame.values);
        let mut occupying = Occupying {
            function,
            blocks: &blocks,
            uses: &uses,
            stamps: words.stamps,
            pending: Pending { blocks: words.pending, len: 0 },
            reached_round: 0,
        };
        occupying.ranges_find(&frame.values, words.occupied);
        let mut assign = SlotsAssign {
            order: words.order,
            holders: words.holders,
            renumbered: words.renumbered,
            in_use: &mut self.in_use,
            free: &mut self.free,
            old_slots: 0,
        };
        assign.slots_assign(function, &mut frame, words.occupied);
        assign.slots_renumber(&mut frame);
        frame
    }

    /// Takes back the frame of a function that is written, for the next one to work in.
    pub fn frame_return(&mut self, frame: Frame) {
        self.spare = frame;
    }
}

// ------------------------------------------------------------------------------------------------- the held values

/// Every value the function holds in a slot, each with a slot of its own size: the place of each `local`, the aggregate
/// a `load`, a call or a flagged row gives, a call's vector, the copy of each aggregate a call passes and is not given,
/// and what a C call may pass or return in memory. A `tail_call` may take fewer.
fn held_values_find(function: &IrFunction, passed_without_copy: &[u32], frame: &mut Frame) {
    let is_given = |argument: Value| {
        argument.as_instruction().is_some_and(|index| passed_without_copy.binary_search(&index).is_ok())
    };
    frame.slots.clear();
    frame.values.clear();
    let mut value_add = |instruction: u32, held: Held, slot: Slot| {
        frame.values.push(HeldValue { instruction, held, slot: index_of(frame.slots.len()) });
        frame.slots.push(slot);
    };
    for (index, instruction) in (0u32..).zip(&function.instructions) {
        if !instruction.opcode.has_slot() {
            continue;
        }
        if let Some(call) = function.c_call(instruction) {
            if let Some(slot) = function.c_slot(instruction.type_word) {
                value_add(index, Held::Own, Slot { size: slot.size, align: slot.align });
            }
            for (position, argument) in (0..).zip(call.arguments) {
                let passed = function.value_type(Value(*argument));
                if let Some(slot) = passed.and_then(|passed| function.c_slot(passed)) {
                    value_add(index, Held::Argument(position), Slot { size: slot.size, align: slot.align });
                }
            }
            continue;
        }
        if holds_own(instruction)
            && let Some((size, align)) = function.size_align(instruction.type_word)
        {
            value_add(index, Held::Own, Slot { size, align });
        }
        for (position, argument) in (0..).zip(function.passed_arguments(instruction)) {
            let passed = function.value_type(Value(*argument)).filter(|passed| passed.as_layout().is_some());
            let Some((size, align)) = passed.and_then(|passed| function.size_align(passed)) else { continue };
            if !is_given(Value(*argument)) {
                value_add(index, Held::Argument(position), Slot { size, align });
            }
        }
    }
}

/// Whether a row of `Opcode::has_slot` has a slot for the place or the value it gives. A `tail_call`'s result is
/// written where its caller's is.
fn holds_own(instruction: &Instruction) -> bool {
    let Instruction { opcode, type_word, .. } = *instruction;
    if opcode == Opcode::Local {
        return true;
    }
    if opcode == Opcode::TailCall {
        return false;
    }
    let is_call = matches!(opcode, Opcode::Call | Opcode::CallValue);
    type_word.as_layout().is_some() || (is_call && type_word.as_vector().is_some())
}

// ------------------------------------------------------------------------------------------------------- the blocks

/// The edges of a function's blocks, each block's predecessors and successors one after another; `has_back_edge` is
/// whether an edge goes to the block it leaves or to one before it, so that the function may loop.
struct Blocks<'words> {
    predecessor_starts: &'words [u32],
    predecessors: &'words [u32],
    successor_starts: &'words [u32],
    successors: &'words [u32],
    has_back_edge: bool,
}

impl<'words> Blocks<'words> {
    fn predecessors_of(&self, block: u32) -> &[u32] {
        let range = self.predecessor_starts[block as usize]..self.predecessor_starts[block as usize + 1];
        &self.predecessors[range.start as usize..range.end as usize]
    }

    fn successors_of(&self, block: u32) -> &[u32] {
        let range = self.successor_starts[block as usize]..self.successor_starts[block as usize + 1];
        &self.successors[range.start as usize..range.end as usize]
    }

    /// Reads the edges of every block of `function` into the lists, which `Counts` sized and which begin at zero.
    /// `None` where an edge names a block the function lacks or a terminator is missing.
    fn link(function: &IrFunction, lists: BlockLists<'words>) -> Option<Self> {
        let BlockLists { predecessor_starts, predecessors, successor_starts, successors } = lists;
        let count = function.blocks.len();
        let mut has_back_edge = false;
        let mut is_in_range = true;
        edges_each(function, |edge| {
            is_in_range &= (edge.to as usize) < count;
            has_back_edge |= edge.to <= edge.from;
            if is_in_range {
                successor_starts[edge.from as usize + 1] += 1;
                predecessor_starts[edge.to as usize + 1] += 1;
            }
        })?;
        if !is_in_range {
            return None;
        }
        for block in 0..count {
            successor_starts[block + 1] += successor_starts[block];
            predecessor_starts[block + 1] += predecessor_starts[block];
        }
        // The edges of each block go in from its start; the starts are moved on as they fill and moved back.
        edges_each(function, |edge| {
            let successor = &mut successor_starts[edge.from as usize];
            successors[*successor as usize] = edge.to;
            *successor += 1;
            let predecessor = &mut predecessor_starts[edge.to as usize];
            predecessors[*predecessor as usize] = edge.from;
            *predecessor += 1;
        })?;
        for block in (1..=count).rev() {
            successor_starts[block] = successor_starts[block - 1];
            predecessor_starts[block] = predecessor_starts[block - 1];
        }
        successor_starts[0] = 0;
        predecessor_starts[0] = 0;
        Some(Self { predecessor_starts, predecessors, successor_starts, successors, has_back_edge })
    }
}

/// An edge from one block to another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BlockEdge {
    from: u32,
    to: u32,
}
const _: () = assert!(size_of::<BlockEdge>() == 8);

/// Calls `each` with every edge of every block of `function`, in the order of the blocks. `None` where a terminator is
/// missing.
fn edges_each<Each>(function: &IrFunction, mut each: Each) -> Option<()>
where
    Each: FnMut(BlockEdge),
{
    for (index, block) in (0u32..).zip(&function.blocks) {
        let last = (block.instructions_start + block.instruction_count).checked_sub(1)?;
        function.edges_walk(function.instruction(last)?, |edge| each(BlockEdge { from: index, to: edge.block }))?;
    }
    Some(())
}

/// The block that holds the instruction.
fn block_of(function: &IrFunction, instruction: u32) -> u32 {
    let after = function.blocks.partition_point(|block| block.instructions_start <= instruction);
    index_of(after.saturating_sub(1))
}

/// The first and last instruction of a block.
fn block_span(function: &IrFunction, block: u32) -> Occupied {
    let block = function.blocks[block as usize];
    let last = (block.instructions_start + block.instruction_count).saturating_sub(1);
    Occupied { first_instruction: block.instructions_start, last_instruction: last.max(block.instructions_start) }
}

// --------------------------------------------------------------------------------------------------------- the uses

/// An instruction that reads or writes the bytes of a held value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Use {
    value: u32,
    instruction: u32,
}
const _: () = assert!(size_of::<Use>() == 8);

/// What the instructions do with the held values: each use by value and then by instruction, and whether the address
/// of each value went where no operand shows what is done with it, so that it may be read and written at any later
/// instruction, `is_escaped` as 0 or 1. `held_by` says for each instruction the value in whose slot its result lies:
/// its own, or the one a `field` or `element` steps into.
struct Uses<'words> {
    uses: &'words mut Vec<Use>,
    is_escaped: &'words mut [u32],
    held_by: &'words mut [u32],
}

impl Uses<'_> {
    /// The instructions that use `value`, in their order.
    fn uses_of_value(&self, value: u32) -> &[Use] {
        let start = self.uses.partition_point(|used| used.value < value);
        let end = self.uses.partition_point(|used| used.value <= value);
        &self.uses[start..end]
    }

    /// Whether the address of `value` went on.
    fn is_escaped(&self, value: u32) -> bool {
        self.is_escaped[value as usize] != 0
    }

    /// Walks the instructions of `function` once and notes how each of `values` is used.
    fn find(&mut self, function: &IrFunction, values: &[HeldValue]) {
        self.uses.clear();
        self.held_by.fill(NO_VALUE);
        for (index, instruction) in (0u32..).zip(&function.instructions) {
            self.operands_use(function, index, instruction);
            let held_from = values.partition_point(|value| value.instruction < index);
            let given = values[held_from..].iter().take_while(|value| value.instruction == index);
            let own = given.clone().position(|value| value.held == Held::Own);
            // A vector is read from its slot at once.
            let is_kept = instruction.opcode == Opcode::Local || instruction.type_word.as_layout().is_some();
            if let Some(own) = own.filter(|_| is_kept) {
                self.held_by[index as usize] = index_of(held_from + own);
            }
        }
        // Each value's uses together, in the order of the instructions.
        self.uses.sort_unstable();
    }

    /// Notes what `instruction`, at `index`, does with the values held before it.
    fn operands_use(&mut self, function: &IrFunction, index: u32, instruction: &Instruction) {
        let steps = matches!(instruction.opcode, Opcode::Field | Opcode::Element);
        let places = places_accessed(instruction.opcode);
        let mut position = 0;
        function.operands_visit(instruction, |operand| {
            let single;
            let read: &[u32] = if let Operand::Value(value) = operand {
                single = [value.0];
                &single
            } else if let Operand::Arguments(values) = operand {
                values
            } else if let Operand::Edge(_, edge) = operand {
                edge.arguments
            } else {
                return;
            };
            for &value in read {
                let is_place = position < places;
                position += 1;
                let Some(held) = self.holder_of(Value(value)) else { continue };
                if steps && is_place {
                    self.held_by[index as usize] = held;
                    continue;
                }
                self.uses.push(Use { value: held, instruction: index });
                let is_aggregate = function.value_type(Value(value)).is_some_and(|read| read.as_layout().is_some());
                if !is_aggregate && !is_place {
                    self.is_escaped[held as usize] = 1;
                }
            }
        });
    }

    fn holder_of(&self, value: Value) -> Option<u32> {
        let holder = self.held_by.get(value.as_instruction()? as usize).copied()?;
        (holder != NO_VALUE).then_some(holder)
    }
}

/// How many of a row's first operands it reads, writes or steps from as places, so their address goes nowhere else.
fn places_accessed(opcode: Opcode) -> u32 {
    if opcode == Opcode::Copy {
        return 2;
    }
    let accesses_one = matches!(
        opcode,
        Opcode::Load
            | Opcode::Store
            | Opcode::Field
            | Opcode::Element
            | Opcode::AtomicLoad
            | Opcode::AtomicStore
            | Opcode::AtomicRmw
            | Opcode::CompareExchange
            | Opcode::CompareExchangeWeak
    );
    u32::from(accesses_one)
}

// ------------------------------------------------------------------------------------------------- the occupied range

/// The blocks still to walk, in a list that holds one more than the function has blocks, which no walk passes since
/// it stamps each block it pushes.
struct Pending<'words> {
    blocks: &'words mut [u32],
    len: usize,
}

impl Pending<'_> {
    fn push(&mut self, block: u32) {
        self.blocks[self.len] = block;
        self.len += 1;
    }

    fn pop(&mut self) -> Option<u32> {
        self.len = self.len.checked_sub(1)?;
        Some(self.blocks[self.len])
    }

    fn clear(&mut self) {
        self.len = 0;
    }
}

/// Finds the instructions at which each value is needed. `stamps` holds, for each block, the token of the value last
/// walked there, so none is walked twice, `pending` the blocks still to walk, and `reached_round` counts the values
/// walked forward, each with a stamp of its own.
struct Occupying<'function, 'words> {
    function: &'function IrFunction,
    blocks: &'function Blocks<'words>,
    uses: &'function Uses<'words>,
    stamps: &'words mut [u32],
    pending: Pending<'words>,
    reached_round: u32,
}

impl Occupying<'_, '_> {
    /// Puts into `occupied` the first and last instruction at which each of `values` is needed, two words for each.
    fn ranges_find(&mut self, values: &[HeldValue], occupied: &mut [u32]) {
        for (position, value) in (0u32..).zip(values) {
            let range = self.range_find(position, value.instruction);
            occupied[2 * position as usize] = range.first_instruction;
            occupied[2 * position as usize + 1] = range.last_instruction;
        }
    }

    /// The range of the value at `position` that the instruction `own` gives.
    fn range_find(&mut self, position: u32, own: u32) -> Occupied {
        let (function, uses) = (self.function, self.uses);
        let token = position + 1;
        let own_block = block_of(function, own);
        let mut range = Occupied { first_instruction: own, last_instruction: own };
        let is_escaped = uses.is_escaped(position);
        if is_escaped {
            let end = lifetime_end(function, own);
            range.last_instruction = end.saturating_sub(1).max(own);
            if self.blocks.has_back_edge {
                range.first_instruction = self.first_reachable(own, end);
            }
        }
        let mut first_use = u32::MAX;
        let mut is_used_elsewhere = false;
        for found in uses.uses_of_value(position) {
            first_use = first_use.min(found.instruction);
            range.last_instruction = range.last_instruction.max(found.instruction);
            let block = block_of(function, found.instruction);
            if block == own_block {
                continue;
            }
            is_used_elsewhere = true;
            range.first_instruction = range.first_instruction.min(block_span(function, block).first_instruction);
            if self.stamps[block as usize] != token {
                self.stamps[block as usize] = token;
                self.pending.push(block);
            }
        }
        if !self.walk_back(own_block, token, &mut range) {
            return Occupied { first_instruction: 0, last_instruction: index_of(function.instructions.len()) - 1 };
        }
        // A `local` holds nothing before the first write to it.
        let is_local = function.instructions[own as usize].opcode == Opcode::Local;
        if is_local && !is_used_elsewhere && !is_escaped && first_use != u32::MAX {
            range.first_instruction = first_use;
        }
        range
    }

    /// Walks the blocks back from those that use a value to the one that gives it, taking in each block where the value
    /// is needed at its start; `false` where a block is entered from no other and does not give it, which verified IR
    /// has none of among the blocks that are reached.
    fn walk_back(&mut self, own_block: u32, token: u32, range: &mut Occupied) -> bool {
        while let Some(block) = self.pending.pop() {
            let predecessors = self.blocks.predecessors_of(block);
            if predecessors.is_empty() {
                self.pending.clear();
                return false;
            }
            for &before in predecessors {
                let span = block_span(self.function, before);
                range.last_instruction = range.last_instruction.max(span.last_instruction);
                if before == own_block {
                    continue;
                }
                range.first_instruction = range.first_instruction.min(span.first_instruction);
                if self.stamps[before as usize] != token {
                    self.stamps[before as usize] = token;
                    self.pending.push(before);
                }
            }
        }
        true
    }

    /// The first instruction of the first block that a path from the instruction `own` reaches before one at or after
    /// `end`, which a loop may take before it; `own` where no path comes back to a block before it.
    fn first_reachable(&mut self, own: u32, end: u32) -> u32 {
        // A stamp no value's token takes, so it never meets those of the walk back.
        self.reached_round += 1;
        let reached = u32::MAX - self.reached_round;
        let mut earliest = own;
        self.pending.push(block_of(self.function, own));
        while let Some(entered) = self.pending.pop() {
            if block_span(self.function, entered).last_instruction >= end {
                continue;
            }
            for &after in self.blocks.successors_of(entered) {
                let begins = block_span(self.function, after).first_instruction;
                if self.stamps[after as usize] == reached || begins >= end {
                    continue;
                }
                self.stamps[after as usize] = reached;
                earliest = earliest.min(begins);
                self.pending.push(after);
            }
        }
        earliest
    }
}

/// The instruction before which a pointer to what `instruction` holds is used, the function's end where its lifetime
/// is not stated.
fn lifetime_end(function: &IrFunction, instruction: u32) -> u32 {
    function.lifetime_end(instruction).unwrap_or_else(|| index_of(function.instructions.len()))
}

// ------------------------------------------------------------------------------------------------- the slot assignment

/// A slot in use, ordered by the last instruction that needs what it holds.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct SlotInUse {
    last_instruction: u32,
    value: u32,
}
const _: () = assert!(size_of::<SlotInUse>() == 8);

/// A free slot, by its size and alignment, so one of the same kind is found at once.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct SlotFree {
    slot: Slot,
    index: u32,
}
const _: () = assert!(size_of::<SlotFree>() == 24);

/// The lists the slots are given with: the values by their first instruction, the slots in use and those free, the
/// value each slot holds, and the new number of each slot. The slots of the values before sharing stay in `frame` while
/// the slots they share are added after them, `old_slots` of the first kind; renumbering then moves those to the front.
struct SlotsAssign<'words> {
    order: &'words mut [u32],
    holders: &'words mut [u32],
    renumbered: &'words mut [u32],
    in_use: &'words mut BinaryHeap<Reverse<SlotInUse>>,
    free: &'words mut Vec<SlotFree>,
    old_slots: usize,
}

impl SlotsAssign<'_> {
    /// Gives each value of `frame` a slot, those needed first first.
    fn slots_assign(&mut self, function: &IrFunction, frame: &mut Frame, occupied: &[u32]) {
        let occupied_of = |value: u32| Occupied {
            first_instruction: occupied[2 * value as usize],
            last_instruction: occupied[2 * value as usize + 1],
        };
        self.old_slots = frame.slots.len();
        for (value, place) in (0u32..).zip(self.order.iter_mut()) {
            *place = value;
        }
        self.order.sort_unstable_by_key(|&value| (occupied_of(value).first_instruction, value));
        self.in_use.clear();
        self.free.clear();
        for position in 0..self.order.len() {
            let value = self.order[position];
            let range = occupied_of(value);
            while let Some(Reverse(ended)) =
                self.in_use.peek().copied().filter(|Reverse(slot)| slot.last_instruction < range.first_instruction)
            {
                self.in_use.pop();
                let slot = frame.values[ended.value as usize].slot;
                // Not one that a copy of the value took over.
                if self.holders[slot as usize] == ended.value {
                    let kind = frame.slots[ended.value as usize];
                    let place = self.free.partition_point(|found| *found < SlotFree { slot: kind, index: slot });
                    self.free.insert(place, SlotFree { slot: kind, index: slot });
                }
            }
            let size = frame.slots[value as usize];
            let copied = frame.value_copied_from(function, value, range.first_instruction).filter(|&from| {
                let ended = occupied_of(from);
                ended.first_instruction < range.first_instruction
                    && ended.last_instruction == range.first_instruction
                    && frame.slots[from as usize] == size
            });
            let slot = match copied {
                Some(from) => frame.values[from as usize].slot,
                None => self.free_take(size).unwrap_or(index_of(frame.slots.len() - self.old_slots)),
            };
            if slot as usize == frame.slots.len() - self.old_slots {
                frame.slots.push(size);
            }
            self.holders[slot as usize] = value;
            frame.values[value as usize].slot = slot;
            self.in_use.push(Reverse(SlotInUse { last_instruction: range.last_instruction, value }));
        }
    }

    /// Takes a free slot of `kind`, the one of the lowest index.
    fn free_take(&mut self, kind: Slot) -> Option<u32> {
        let place = self.free.partition_point(|found| found.slot < kind);
        let found = self.free.get(place).filter(|found| found.slot == kind)?;
        let index = found.index;
        self.free.remove(place);
        Some(index)
    }

    /// Numbers the slots in the order codegen asks for them, by the first instruction that holds something in each,
    /// which is the order their bytes take one after another, `Frame::bytes`.
    fn slots_renumber(&mut self, frame: &mut Frame) {
        let old = self.old_slots;
        self.renumbered[..frame.slots.len() - old].fill(u32::MAX);
        let mut count = 0;
        for value in &mut frame.values {
            let slot = &mut self.renumbered[value.slot as usize];
            if *slot == u32::MAX {
                *slot = index_of(count);
                frame.slots[count] = frame.slots[old + value.slot as usize];
                count += 1;
            }
            value.slot = *slot;
        }
        frame.slots.truncate(count);
    }
}
