//! `crates/backend/src/ir/frame.rs`: which values share a stack slot. Small functions show what shares and what does
//! not by the size of the frame, and `path_walk` holds every slot of random functions to what is read from it along
//! random paths.

use backend::ir::frame::{Frame, FrameScratch, Held};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, IrFunction, SymbolKind, Symbols, Type, Value};
use fuzz::generate_ir::module_random_blocks;
use harness::sim::{Random, Seed};

use super::function_module;

const SEEDS: u64 = 400;
/// The paths `path_walk` takes through each function, and the instructions of each.
const PATHS: u64 = 8;
const PATH_INSTRUCTIONS_MAX: usize = 400;

const POINTER: Type = Type::class(Class::Pointer);

/// The frame's bytes of a function that takes a pointer, its body given a layout of 32 bytes.
fn frame_of<Body>(body: Body) -> u64
where
    Body: FnOnce(&mut FunctionBuilder, &mut Symbols, Type),
{
    let module = function_module(&[POINTER], Type::VOID, |builder, symbols| {
        let word = Type::class(Class::U64);
        let layout = builder.layout_add(32, 8, &[(0, word), (8, word), (16, word), (24, word)]);
        body(builder, symbols, layout);
        None
    });
    assert_eq!(backend::ir::module_verify(&module), Ok(()));
    Frame::shared(&module.functions[0]).bytes()
}

/// Reads a field of the aggregate at `place`.
fn field_read(builder: &mut FunctionBuilder, layout: Type, place: Value) {
    let field = builder.field(layout, place, 1);
    builder.load(Type::class(Class::U64), field);
}

/// Hands `value` over to a function of another module.
fn value_hand_over(builder: &mut FunctionBuilder, symbols: &mut Symbols, value: Value) {
    let callee = symbols.add(SymbolKind::Function, b"unit.other");
    builder.call(callee, Type::VOID, &[value]);
}

#[test]
fn values_read_one_after_another_share_a_slot() {
    let frame = frame_of(|builder, _, layout| {
        for _ in 0..50 {
            let loaded = builder.load(layout, builder.parameter(0));
            field_read(builder, layout, loaded);
        }
    });
    assert_eq!(frame, 32);
}

#[test]
fn values_needed_together_have_a_slot_each() {
    let frame = frame_of(|builder, _, layout| {
        let values = [(); 3].map(|()| builder.load(layout, builder.parameter(0)));
        values.iter().for_each(|&value| field_read(builder, layout, value));
    });
    assert_eq!(frame, 3 * 32);
}

/// What a literal is: built in a slot, loaded whole, and copied into the local it is the value of.
#[test]
fn a_copy_of_a_value_nothing_reads_again_takes_its_slot() {
    let frame = |reads_first_again: bool| {
        frame_of(move |builder, _, layout| {
            let built = builder.local(layout);
            let field = builder.field(layout, built, 0);
            let zero = builder.integer(Class::U64, 0);
            builder.store(Type::class(Class::U64), field, zero);
            let loaded = builder.load(layout, built);
            let local = builder.local(layout);
            builder.copy(layout, local, loaded);
            field_read(builder, layout, local);
            if reads_first_again {
                field_read(builder, layout, built);
            }
        })
    };
    assert_eq!(frame(false), 32);
    assert_eq!(frame(true), 2 * 32);
}

/// A loop that reads `layout` from memory each time around, and a value from before it where `reads_outer`.
fn loop_frame(reads_outer: bool) -> u64 {
    frame_of(move |builder, _, layout| {
        let outer = builder.load(layout, builder.parameter(0));
        field_read(builder, layout, outer);
        let start = builder.integer(Class::U64, 0);
        let (head, after) = (builder.label(), builder.label());
        builder.jump(head.block(), &[start]);
        builder.label_begin(head, &[Type::class(Class::U64)]);
        let count = builder.argument(0);
        if reads_outer {
            field_read(builder, layout, outer);
        }
        let inner = builder.load(layout, builder.parameter(0));
        field_read(builder, layout, inner);
        let one = builder.integer(Class::U64, 1);
        let next = builder.binary(Opcode::AddWrap, Type::class(Class::U64), count, one);
        let more = builder.compare(Opcode::CompareLess, next, one);
        builder.branch(more, (head.block(), &[next]), (after.block(), &[]));
        builder.label_begin(after, &[]);
    })
}

#[test]
fn a_value_a_loop_reads_is_needed_in_the_whole_loop() {
    assert_eq!(loop_frame(false), 32);
    assert_eq!(loop_frame(true), 2 * 32, "the next iteration reads it after the slot below it was written");
}

/// What a callee may keep, the address of a local passed to it, is kept to the function's end.
#[test]
fn a_slot_whose_address_is_passed_on_is_kept_to_the_end_of_the_function() {
    let frame = |passes: bool| {
        frame_of(move |builder, symbols, layout| {
            for _ in 0..10 {
                let local = builder.local(layout);
                if passes {
                    value_hand_over(builder, symbols, local);
                } else {
                    field_read(builder, layout, local);
                }
            }
        })
    };
    assert_eq!(frame(false), 32, "a local read in its own block holds nothing after it");
    assert_eq!(frame(true), 10 * 32, "the callee may have kept the address");
}

#[test]
fn a_slot_whose_address_is_passed_on_is_kept_until_its_lifetime_ends() {
    let frame = |ends: bool| {
        frame_of(move |builder, symbols, layout| {
            for _ in 0..10 {
                let scope = builder.slots_live_count();
                let local = builder.local(layout);
                value_hand_over(builder, symbols, local);
                if ends {
                    builder.lifetimes_end(scope..builder.slots_live_count());
                }
            }
        })
    };
    assert_eq!(frame(true), 32);
    assert_eq!(frame(false), 10 * 32, "the callee may have kept the address");
}

/// A name of an outer scope given a value made in an inner one.
#[test]
fn a_value_named_in_an_outer_scope_lives_as_long_as_the_name() {
    let frame = frame_of(|builder, symbols, layout| {
        let scope = builder.slots_live_count();
        let made = builder.load(layout, builder.parameter(0));
        builder.lifetimes_end(scope..builder.slots_live_count());
        builder.lifetime_extend(made);
        let place = builder.field(layout, made, 0);
        value_hand_over(builder, symbols, place);
        let later = builder.load(layout, builder.parameter(0));
        field_read(builder, layout, later);
        builder.lifetimes_end(scope..builder.slots_live_count());
    });
    assert_eq!(frame, 2 * 32);
}

/// A lifetime that ends where a loop's body ends keeps the slot of the iteration before out of the blocks of the next
/// one that come first, and no further.
#[test]
fn a_lifetime_ends_the_slot_of_a_local_in_a_loop_body() {
    let frame = |ends: bool| {
        frame_of(move |builder, symbols, layout| {
            let start = builder.integer(Class::U64, 0);
            let (head, after) = (builder.label(), builder.label());
            builder.jump(head.block(), &[start]);
            builder.label_begin(head, &[Type::class(Class::U64)]);
            let count = builder.argument(0);
            let before = builder.load(layout, builder.parameter(0));
            field_read(builder, layout, before);
            let scope = builder.slots_live_count();
            let local = builder.local(layout);
            value_hand_over(builder, symbols, local);
            if ends {
                builder.lifetimes_end(scope..builder.slots_live_count());
            }
            let one = builder.integer(Class::U64, 1);
            let next = builder.binary(Opcode::AddWrap, Type::class(Class::U64), count, one);
            let more = builder.compare(Opcode::CompareLess, next, one);
            builder.branch(more, (head.block(), &[next]), (after.block(), &[]));
            builder.label_begin(after, &[]);
        })
    };
    assert_eq!(frame(true), 32, "the body ends before the loop is entered again");
    assert_eq!(frame(false), 2 * 32);
}

/// A value that crosses blocks is needed in each block on the paths from where it is given to where it is used.
#[test]
fn a_value_used_in_a_later_block_is_needed_in_the_blocks_between() {
    let frame = |between_reads: bool| {
        frame_of(move |builder, _, layout| {
            let kept = builder.load(layout, builder.parameter(0));
            let (middle, end) = (builder.label(), builder.label());
            builder.jump(middle.block(), &[]);
            builder.label_begin(middle, &[]);
            let other = builder.load(layout, builder.parameter(0));
            field_read(builder, layout, other);
            if between_reads {
                field_read(builder, layout, kept);
            }
            builder.jump(end.block(), &[]);
            builder.label_begin(end, &[]);
            if !between_reads {
                field_read(builder, layout, kept);
            }
        })
    };
    assert_eq!(frame(true), 2 * 32);
    assert_eq!(frame(false), 2 * 32, "`kept` is read after the block that gives `other`");
}

/// A value of both arms of a branch is needed in neither of them after its last use there.
#[test]
fn values_of_the_two_arms_of_a_branch_share_a_slot() {
    let frame = frame_of(|builder, _, layout| {
        let (left, right, end) = (builder.label(), builder.label(), builder.label());
        let condition = builder.integer(Class::B1, 1);
        builder.branch(condition, (left.block(), &[]), (right.block(), &[]));
        for arm in [left, right] {
            builder.label_begin(arm, &[]);
            let loaded = builder.load(layout, builder.parameter(0));
            field_read(builder, layout, loaded);
            builder.jump(end.block(), &[]);
        }
        builder.label_begin(end, &[]);
    });
    assert_eq!(frame, 32);
}

/// Blocks laid out in another order than control takes them in: what each holds is needed in it alone, so they share.
#[test]
fn blocks_laid_out_against_the_order_of_control_share_what_each_holds() {
    let frame = |swapped: bool| {
        frame_of(move |builder, _, layout| {
            let (first, second, end) = (builder.label(), builder.label(), builder.label());
            builder.jump(first.block(), &[]);
            let order = if swapped { [(second, end), (first, second)] } else { [(first, second), (second, end)] };
            for (label, next) in order {
                builder.label_begin(label, &[]);
                let loaded = builder.load(layout, builder.parameter(0));
                field_read(builder, layout, loaded);
                builder.jump(next.block(), &[]);
            }
            builder.label_begin(end, &[]);
        })
    };
    assert_eq!(frame(false), 32);
    assert_eq!(frame(true), 32);
}

/// A loop whose body gives a local that it passes on in one iteration and reads in the next keeps that local's slot
/// from the blocks before it in the loop: the callee may hold the address of the last iteration's.
#[test]
fn a_local_passed_on_in_a_loop_is_kept_in_the_whole_loop() {
    let frame = |passes: bool| {
        frame_of(move |builder, symbols, layout| {
            let start = builder.integer(Class::U64, 0);
            let (head, after) = (builder.label(), builder.label());
            builder.jump(head.block(), &[start]);
            builder.label_begin(head, &[Type::class(Class::U64)]);
            let count = builder.argument(0);
            let before = builder.load(layout, builder.parameter(0));
            field_read(builder, layout, before);
            let local = builder.local(layout);
            if passes {
                value_hand_over(builder, symbols, local);
            }
            let one = builder.integer(Class::U64, 1);
            let next = builder.binary(Opcode::AddWrap, Type::class(Class::U64), count, one);
            let more = builder.compare(Opcode::CompareLess, next, one);
            builder.branch(more, (head.block(), &[next]), (after.block(), &[]));
            builder.label_begin(after, &[]);
        })
    };
    assert_eq!(frame(false), 32, "the local is never used, so it shares the loaded value's slot");
    assert_eq!(frame(true), 2 * 32, "the loaded value of the next iteration is read while the callee holds the local");
}

// ------------------------------------------------------------------------------------------------------- random paths

/// What the slots of a frame hold along one path, each value named by the instruction that gives it: what was written
/// last to each slot, the value in whose slot each instruction's result lies, the values written since they were given
/// and those whose address went elsewhere, where the lifetime of each instruction's slot ends, `u32::MAX` for none, and
/// whether it has ended on this path: a read after that waits for the instruction to give its value again, which a path
/// need not do in random IR.
struct SlotContents<'function> {
    function: &'function IrFunction,
    frame: &'function Frame,
    contents: Vec<Option<(u32, Held)>>,
    held_by: Vec<Option<u32>>,
    written: Vec<bool>,
    escaped: Vec<u32>,
    lifetime_ends: Vec<u32>,
    is_lifetime_ended: Vec<bool>,
}

impl SlotContents<'_> {
    fn slot_of(&self, value: u32) -> u32 {
        self.frame.slot_of(value, Held::Own).expect("a held value has a slot").index
    }

    fn holder_of(&self, value: u32) -> Option<u32> {
        self.held_by.get(Value(value).as_instruction()? as usize).copied().flatten()
    }

    fn read(&self, value: u32, at: u32) {
        let is_live = |&held: &u32| self.written[held as usize] && !self.is_lifetime_ended[held as usize];
        let Some(held) = self.holder_of(value).filter(is_live) else { return };
        let found = self.contents[self.slot_of(held) as usize];
        assert_eq!(found, Some((held, Held::Own)), "%{at} reads %{held}\n{:?}", self.function);
    }

    fn write(&mut self, place: u32) {
        let Some(held) = self.holder_of(place) else { return };
        let slot = self.slot_of(held);
        self.contents[slot as usize] = Some((held, Held::Own));
        self.written[held as usize] = true;
    }

    /// An operand that is an address handed on, which is written and read behind it from now on.
    fn hand_on(&mut self, value: u32, at: u32) {
        self.read(value, at);
        let is_address = self.function.value_type(Value(value)) == Some(POINTER);
        let Some(held) = self.holder_of(value).filter(|_| is_address) else { return };
        self.write(value);
        self.escaped.push(held);
    }

    fn escaped_hold(&mut self, at: u32) {
        for &held in &self.escaped {
            let found = self.contents[self.slot_of(held) as usize];
            assert_eq!(found, Some((held, Held::Own)), "%{held} is lost at %{at}\n{:?}", self.function);
        }
    }

    /// Takes the instruction at `at`: what it reads, what it writes, then what it gives.
    fn instruction_take(&mut self, at: u32) {
        for &held in self.escaped.iter().filter(|&&held| self.lifetime_ends[held as usize] <= at) {
            self.is_lifetime_ended[held as usize] = true;
        }
        let ends = &self.lifetime_ends;
        self.escaped.retain(|&held| at < ends[held as usize]);
        let instruction = self.function.instructions[at as usize];
        let [first, second] = instruction.operands;
        let opcode = instruction.opcode;
        if matches!(opcode, Opcode::Field | Opcode::Element) {
            self.held_by[at as usize] = self.holder_of(first);
            return;
        }
        if matches!(opcode, Opcode::Load | Opcode::AtomicLoad) {
            self.read(first, at);
        } else if opcode == Opcode::Return {
            self.hand_on(first, at);
        } else if opcode == Opcode::Store {
            self.hand_on(second, at);
            self.write(first);
        } else if opcode == Opcode::Copy {
            self.read(second, at);
            self.write(first);
        } else if matches!(opcode, Opcode::Call | Opcode::CallValue | Opcode::TailCall) {
            if opcode == Opcode::CallValue {
                self.hand_on(first, at);
            }
            self.arguments_pass(at);
        } else if matches!(opcode, Opcode::Jump | Opcode::Branch | Opcode::Switch) {
            let edges = self.function.edges(&instruction).expect("the edges of a terminator");
            edges.iter().flat_map(|edge| edge.arguments).for_each(|&value| self.hand_on(value, at));
        }
        if let Some(slot) = self.frame.slot_of(at, Held::Own) {
            // A vector is read from its slot at once.
            let is_kept = instruction.opcode == Opcode::Local || instruction.type_word.as_layout().is_some();
            self.held_by[at as usize] = is_kept.then_some(at);
            self.written[at as usize] = instruction.opcode != Opcode::Local;
            self.escaped.retain(|&held| held != at);
            self.is_lifetime_ended[at as usize] = false;
            if instruction.opcode != Opcode::Local {
                self.contents[slot.index as usize] = Some((at, Held::Own));
            }
        }
        self.escaped_hold(at);
    }

    /// Copies each argument that is not given to its slot, in order, and holds them all to be there at the call.
    fn arguments_pass(&mut self, at: u32) {
        let instruction = self.function.instructions[at as usize];
        let arguments = self.function.passed_arguments(&instruction);
        let mut slots = Vec::new();
        for (position, &argument) in (0..).zip(arguments) {
            self.hand_on(argument, at);
            if let Some(slot) = self.frame.slot_of(at, Held::Argument(position)) {
                self.contents[slot.index as usize] = Some((at, Held::Argument(position)));
                slots.push((slot.index, Held::Argument(position)));
            }
        }
        arguments.iter().for_each(|&argument| self.read(argument, at));
        for (slot, held) in slots {
            assert_eq!(self.contents[slot as usize], Some((at, held)), "an argument of %{at} was written over");
            let own = self.frame.slot_of(at, Held::Own).map(|own| own.index);
            assert_ne!(own, Some(slot), "%{at} returns over its argument");
        }
    }
}

/// Where the lifetime of each instruction's slot ends, `u32::MAX` for none.
fn lifetime_ends(function: &IrFunction) -> Vec<u32> {
    let mut ends = vec![u32::MAX; function.instructions.len()];
    for lifetime in function.lifetimes() {
        ends[lifetime.instruction as usize] = lifetime.end;
    }
    ends
}

/// The function with a lifetime for about half of its slots, each ending somewhere after the last instruction that
/// names the slot's value, directly or through a `field` or an `element` of it, as the lowering ends one after the last
/// use of the name; an operand word that may be a list's index counts as a mention too, which only ends it later.
fn lifetimes_given(function: &IrFunction, random: &mut Random) -> IrFunction {
    let count = function.instructions.len();
    let mut last_mention: Vec<u32> = (0..).take(count).collect();
    fn mention(last_mention: &mut [u32], value: u32, by: u32) {
        let in_function = |&index: &u32| (index as usize) < last_mention.len();
        if let Some(index) = Value(value).as_instruction().filter(in_function) {
            last_mention[index as usize] = last_mention[index as usize].max(by);
        }
    }
    for (by, instruction) in (0u32..).zip(&function.instructions) {
        instruction.operands.iter().for_each(|&word| mention(&mut last_mention, word, by));
        function.passed_arguments(instruction).iter().for_each(|&word| mention(&mut last_mention, word, by));
        let is_terminator = instruction.opcode.is_terminator();
        let edges = if is_terminator { function.edges(instruction).unwrap_or_default() } else { Vec::new() };
        edges.iter().flat_map(|edge| edge.arguments).for_each(|&word| mention(&mut last_mention, word, by));
    }
    for (by, instruction) in function.instructions.iter().enumerate().rev() {
        if matches!(instruction.opcode, Opcode::Field | Opcode::Element) {
            let reached = last_mention[by];
            mention(&mut last_mention, instruction.operands[0], reached);
        }
    }
    let mut lifetimes = Vec::new();
    for (index, instruction) in (0u32..).zip(&function.instructions) {
        if instruction.opcode.has_slot() && random.below(2) == 0 {
            let earliest_end = last_mention[index as usize].max(index) + 1;
            let room = u64::try_from(count).expect("a count") - u64::from(earliest_end) + 1;
            let end = earliest_end + u32::try_from(random.below(room)).expect("below the count");
            lifetimes.push(backend::ir::Lifetime { instruction: index, end });
        }
    }
    let mut given = function.clone();
    given.lifetimes_set(&lifetimes);
    given
}

/// Follows one random path through the function.
fn path_walk(function: &IrFunction, frame: &Frame, random: &mut Random) {
    let mut walk = SlotContents {
        function,
        frame,
        contents: vec![None; frame.slot_count()],
        held_by: vec![None; function.instructions.len()],
        written: vec![false; function.instructions.len()],
        escaped: Vec::new(),
        lifetime_ends: lifetime_ends(function),
        is_lifetime_ended: vec![false; function.instructions.len()],
    };
    let mut block = function.entry().copied();
    let mut steps = 0;
    while let Some(entered) = block.filter(|_| steps < PATH_INSTRUCTIONS_MAX) {
        let end = entered.instructions_start + entered.instruction_count;
        (entered.instructions_start..end).for_each(|at| walk.instruction_take(at));
        steps += entered.instruction_count as usize;
        let edges = function.edges(&function.instructions[end as usize - 1]).expect("the edges of a terminator");
        let taken = (!edges.is_empty()).then(|| random.below(edges.len() as u64) as usize);
        block = taken.map(|taken| function.blocks[edges[taken].block as usize]);
    }
}

/// The bytes sharing saved over frames with a slot for each value, in the functions as generated, whose slots live to
/// their end, and in the same with lifetimes for some of the slots.
#[derive(Default)]
pub(crate) struct Saved {
    pub(crate) without_lifetimes: u64,
    pub(crate) with_lifetimes: u64,
}

/// Holds the shared frame of each function, as generated and with lifetimes, to the paths through it, and gives the
/// bytes sharing saved.
pub(crate) fn frames_hold(functions: &[IrFunction], random: &mut Random) -> Saved {
    let mut saved = Saved::default();
    for function in functions {
        let with_lifetimes = lifetimes_given(function, random);
        for (function, saved) in
            [(function, &mut saved.without_lifetimes), (&with_lifetimes, &mut saved.with_lifetimes)]
        {
            let frame = Frame::shared(function);
            *saved += Frame::separate(function).bytes() - frame.bytes();
            for _ in 0..PATHS {
                path_walk(function, &frame, random);
            }
        }
    }
    saved
}

#[test]
fn no_path_reads_a_slot_after_another_value_took_it() {
    let mut saved = Saved::default();
    for seed in 0..SEEDS {
        let mut random = Random::from_seed(Seed(seed));
        let module = module_random_blocks(&mut random, "generated", 3);
        let found = frames_hold(&module.functions, &mut random);
        saved.without_lifetimes += found.without_lifetimes;
        saved.with_lifetimes += found.with_lifetimes;
    }
    assert!(saved.without_lifetimes > 0, "some values share a slot");
    assert!(saved.with_lifetimes > saved.without_lifetimes, "slots end their lifetimes and are shared after them");
}

/// The buffers one function's frame was found in give the next one the frame it would have had alone.
#[test]
fn a_scratch_that_framed_other_functions_gives_the_frame_a_fresh_one_does() {
    for seed in 0..SEEDS {
        let mut random = Random::from_seed(Seed(seed));
        let module = module_random_blocks(&mut random, "generated", 3);
        let mut scratch = FrameScratch::default();
        for function in &module.functions {
            let passed = function.aggregates_passed_without_copy();
            let shared = scratch.shared(function, &passed);
            assert_eq!(shared, Frame::shared(function), "seed {seed}");
            scratch.frame_return(shared);
            let separate = scratch.separate(function, &passed);
            assert_eq!(separate, Frame::separate(function), "seed {seed}");
            scratch.frame_return(separate);
        }
    }
}
