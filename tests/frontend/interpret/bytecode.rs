//! `crates/frontend/src/interpret/bytecode.rs` and the run of what it compiles, over bodies written row by row for
//! what the checker does not write yet and over source for what it does: tail calls, limits, lifetimes, function
//! values, literals, budgets with their call stack, the memo and the diagnostics of failures, R-077, R-080, R-121, R-390.

use std::panic::catch_unwind;
use std::path::Path;
use std::sync::Arc;

use frontend::check::{Expression, Local, Pattern, Place, Statement, Target, Type};
use frontend::database::{Database, Instance};
use frontend::diagnostic::Code;
use frontend::interpret::{
    Budget, Cause, Evaluation, Failure, FileDiagnostic, Limits, Opcode, Value, arguments_join, evaluate,
    failure_diagnostic,
};
use frontend::lang::{Intrinsic, Operation, Scalar, TrapKind};
use fuzz::checkout::library_path;
use fuzz::generate_body::{Rows, TYPES, Written, database_of, database_with, declared, named};
use harness::crash::NotSupported;
use harness::jobs::{ThreadExecutor, map};
use harness::sim::{FileSystem, RealFileSystem};

const U32: Type = Type::scalar(Scalar::U32);
const U64: Type = Type::scalar(Scalar::U64);

fn run_within(
    written: &Written<'_>,
    database: &Database,
    name: &str,
    arguments: &[u128],
    limits: Limits,
) -> Evaluation {
    let instance = declared(database, name);
    let bytecode = written.bytecode(instance).expect("the function is written");
    let bytes: Vec<Vec<Option<u8>>> = arguments
        .iter()
        .zip(&bytecode.parameters)
        .map(|(bits, class)| bits.to_le_bytes()[..class.size() as usize].iter().map(|&byte| Some(byte)).collect())
        .collect();
    let arguments = arguments_join(bytecode, &bytes).expect("the arguments are the parameters'");
    evaluate(database, written, instance, &arguments, limits)
}

fn run(written: &Written<'_>, database: &Database, name: &str, arguments: &[u128]) -> Evaluation {
    run_within(written, database, name, arguments, Limits::BUILD)
}

fn number(evaluation: &Evaluation) -> u128 {
    let value = evaluation.outcome.as_ref().unwrap_or_else(|failure| panic!("{failure:?}"));
    let mut bits = [0; 16];
    bits[..value.bytes().len()].copy_from_slice(value.bytes());
    u128::from_le_bytes(bits)
}

fn cause(evaluation: &Evaluation) -> Cause {
    evaluation.outcome.as_ref().expect_err("the evaluation fails").cause
}

fn opcodes(written: &Written<'_>, instance: Instance) -> Vec<Opcode> {
    let bytecode = written.bytecode(instance).expect("the function is written");
    bytecode.instructions.iter().map(|instruction| instruction.opcode).collect()
}

/// `count(n, total)`: `total` once `n` is zero, else itself on `n - 1` and `total + 1`, its result increased by one
/// after the call when `kept` keeps the frame.
fn count_body(database: &Database, kept: bool) -> frontend::check::CheckedBody {
    let count = declared(database, "count");
    let mut rows = Rows::new(database, &[U64, U64]);
    let (n, zero) = (rows.read_local(0), rows.integer(Scalar::U64, 0));
    let ended = rows.operate(Operation::Equal, Scalar::U64, n, zero);
    let total = rows.read_local(1);
    let done = rows.block(&[Statement::Return(Some(total))], None);
    let (n, one) = (rows.read_local(0), rows.integer(Scalar::U64, 1));
    let less = rows.operate(Operation::Subtract, Scalar::U64, n, one);
    let (total, one) = (rows.read_local(1), rows.integer(Scalar::U64, 1));
    let more = rows.operate(Operation::Add, Scalar::U64, total, one);
    let mut call = rows.call(count, &[less, more], U64);
    if kept {
        let one = rows.integer(Scalar::U64, 1);
        call = rows.operate(Operation::Add, Scalar::U64, call, one);
    }
    let again = rows.block(&[Statement::Return(Some(call))], None);
    let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, done), (&[Pattern::Any], None, again)];
    let switch = rows.switch(ended, &arms, rows.void);
    rows.finish(&[Statement::Expression(switch)])
}

const COUNT: &str = "scope main;\n\nconst count := fn(n: u64, total: u64) -> u64 {\n    return n;\n};\n";

#[test]
fn a_self_call_as_a_return_operand_takes_the_frame() {
    let database = database_of(COUNT);
    let mut written = Written::new(&database);
    written.write(declared(&database, "count"), count_body(&database, false));
    assert!(opcodes(&written, declared(&database, "count")).contains(&Opcode::TailCall));
    let (short, long) = (run(&written, &database, "count", &[10, 0]), run(&written, &database, "count", &[100_000, 0]));
    assert_eq!((number(&short), number(&long)), (10, 100_000));
    assert_eq!((short.steps, long.steps), (11, 100_001), "a call that takes the frame is a call");
    assert_eq!(short.bytes, long.bytes, "the stack does not grow");
}

#[test]
fn a_recursion_uses_the_heap_and_ends_at_the_byte_budget() {
    let database = database_of(COUNT);
    let mut written = Written::new(&database);
    let count = declared(&database, "count");
    written.write(count, count_body(&database, true));
    assert!(!opcodes(&written, count).contains(&Opcode::TailCall));
    let deep = run(&written, &database, "count", &[200_000, 0]);
    assert_eq!(number(&deep), 400_000);
    let limits = Limits { bytes: deep.bytes - 1, ..Limits::BUILD };
    let short = run_within(&written, &database, "count", &[200_000, 0], limits);
    let failure = short.outcome.as_ref().expect_err("a byte is missing");
    assert_eq!(failure.cause, Cause::Exceeded(Budget::Bytes));
    assert_eq!(failure.calls.len(), 1, "one call site, however deep");
    assert_eq!((failure.calls[0].instance, failure.calls[0].count), (count, 200_000));
    let exact = run_within(&written, &database, "count", &[200_000, 0], Limits { bytes: deep.bytes, ..Limits::BUILD });
    assert_eq!(exact, deep);
}

#[test]
fn an_argument_pointing_to_a_local_keeps_the_frame() {
    let source = "scope main;\n\nconst f := fn(p: *u32) -> u32 {\n    return 0;\n};\n";
    let database = database_of(source);
    let f = declared(&database, "f");
    let reading = U32.pointer_to(&database, false);
    let mut rows = Rows::new(&database, &[reading]);
    let local = rows.local(U32, true);
    let one = rows.integer(Scalar::U32, 1);
    let address = rows.address_local(&database, local);
    rows.convert(address, reading);
    let call = rows.call(f, &[address], U32);
    let mut written = Written::new(&database);
    written.write(f, rows.finish(&[Statement::Let { local, value: one }, Statement::Return(Some(call))]));
    let found = opcodes(&written, f);
    assert!(found.contains(&Opcode::Call) && !found.contains(&Opcode::TailCall), "{found:?}");
}

/// A value put into a union's variant is a row behind the variant's, R-120.
#[test]
fn a_wrapped_argument_pointing_to_a_local_keeps_the_frame() {
    let source = "scope main;\n\nconst Held := union { empty; pointer: *mut u32; };\n\n\
                  const f := fn(held: Held) -> u32 {\n    return 0;\n};\n";
    let database = database_of(source);
    let (f, held) = (declared(&database, "f"), named(&database, "Held"));
    let mut rows = Rows::new(&database, &[held]);
    let local = rows.local(U32, true);
    let one = rows.integer(Scalar::U32, 1);
    let wrapped = rows.push(Expression::Error, held);
    let call = rows.call(f, &[wrapped], U32);
    let address = rows.address_local(&database, local);
    rows.body.expressions[wrapped as usize] = Expression::Variant { index: 1, payload: Some(address) };
    let mut written = Written::new(&database);
    written.write(f, rows.finish(&[Statement::Let { local, value: one }, Statement::Return(Some(call))]));
    let found = opcodes(&written, f);
    assert!(found.contains(&Opcode::Call) && !found.contains(&Opcode::TailCall), "{found:?}");
}

const NUMBER: &str = "scope main;\n\nconst f := fn(n: u32) -> u32 {\n    return n;\n};\n";

/// `f` alone, its body written by `write` over its one parameter.
fn number_function(database: &Database, write: impl FnOnce(&mut Rows) -> Vec<Statement>) -> Written<'_> {
    let mut rows = Rows::new(database, &[U32]);
    let statements = write(&mut rows);
    let mut written = Written::new(database);
    written.write(declared(database, "f"), rows.finish(&statements));
    written
}

#[test]
fn a_limit_lets_as_many_back_edges_pass() {
    let database = database_of(NUMBER);
    // Counts `n` down and leaves at zero, `limit iterations 3`.
    let written = number_function(&database, |rows| {
        let left = rows.local(U32, true);
        let start = rows.read_local(0);
        let limit = rows.integer(Scalar::U64, 3);
        let target = rows.target(Target::Loop { limit: Some(limit) });
        let (read, zero) = (rows.read_local(left), rows.integer(Scalar::U32, 0));
        let ended = rows.operate(Operation::Equal, Scalar::U32, read, zero);
        let seven = rows.integer(Scalar::U32, 7);
        let done = rows.block(&[Statement::Return(Some(seven))], None);
        let place = rows.place_local(left);
        let (read, one) = (rows.read(place), rows.integer(Scalar::U32, 1));
        let less = rows.operate(Operation::Subtract, Scalar::U32, read, one);
        let next = rows.block(&[Statement::Assign { place, value: less }, Statement::Continue { target }], None);
        let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, done), (&[Pattern::Any], None, next)];
        let switch = rows.switch(ended, &arms, rows.void);
        let block = rows.block(&[Statement::Expression(switch)], None);
        let repeated = rows.push(Expression::Loop { block, target }, rows.void);
        vec![Statement::Let { local: left, value: start }, Statement::Expression(repeated)]
    });
    let three = run(&written, &database, "f", &[3]);
    assert_eq!((number(&three), three.steps), (7, 4));
    assert_eq!(cause(&run(&written, &database, "f", &[4])), Cause::Trap(TrapKind::Limit));
}

#[test]
fn a_switch_without_a_matching_arm_traps() {
    let database = database_of(NUMBER);
    let written = number_function(&database, |rows| {
        let scrutinee = rows.read_local(0);
        rows.body.integers.extend([4, 5]);
        let nine = rows.integer(Scalar::U32, 9);
        let block = rows.block(&[], Some(nine));
        let patterns = [Pattern::Integer(0), Pattern::Integer(1)];
        let value = rows.switch(scrutinee, &[(&patterns, None, block)], U32);
        vec![Statement::Return(Some(value))]
    });
    assert_eq!(number(&run(&written, &database, "f", &[5])), 9);
    assert_eq!(cause(&run(&written, &database, "f", &[6])), Cause::Trap(TrapKind::Tag));
}

#[test]
fn a_pointer_into_an_ended_block_traps_at_its_read() {
    let database = database_of(NUMBER);
    let written = number_function(&database, |rows| {
        let writing = U32.pointer_to(&database, true);
        let pointer = rows.local(writing, true);
        let outer = rows.local(U32, true);
        let inner = rows.local(U32, true);
        let value = rows.read_local(0);
        let to_outer = rows.address_local(&database, outer);
        let place = rows.place_local(pointer);
        let to_inner = rows.address_local(&database, inner);
        let seven = rows.integer(Scalar::U32, 7);
        let block = rows.block(
            &[Statement::Let { local: inner, value: seven }, Statement::Assign { place, value: to_inner }],
            None,
        );
        let scoped = rows.push(Expression::Block { block, target: None }, rows.void);
        let held = rows.read_local(pointer);
        let pointee = rows.place(Place::Pointee(held), U32);
        let read = rows.read(pointee);
        vec![
            Statement::Let { local: outer, value },
            Statement::Let { local: pointer, value: to_outer },
            Statement::Expression(scoped),
            Statement::Return(Some(read)),
        ]
    });
    assert_eq!(cause(&run(&written, &database, "f", &[1])), Cause::Trap(TrapKind::Memory));
}

#[test]
fn an_operand_is_read_before_a_later_one_writes_it() {
    let database = database_of(NUMBER);
    // `x + { x = 10; x }` over `let mut x = n`.
    let written = number_function(&database, |rows| {
        let x = rows.local(U32, true);
        let start = rows.read_local(0);
        let left = rows.read_local(x);
        let (place, ten) = (rows.place_local(x), rows.integer(Scalar::U32, 10));
        let read = rows.read_local(x);
        let block = rows.block(&[Statement::Assign { place, value: ten }], Some(read));
        let right = rows.push(Expression::Block { block, target: None }, U32);
        let sum = rows.operate(Operation::Add, Scalar::U32, left, right);
        vec![Statement::Let { local: x, value: start }, Statement::Return(Some(sum))]
    });
    assert_eq!(number(&run(&written, &database, "f", &[1])), 11);
}

/// `a + take({ a = 5; 1 })`, where the block is wrapped into the parameter's union and so is a row behind the sum.
#[test]
fn an_operand_is_read_before_a_later_wrapped_one_writes_it() {
    let source = "scope main;\n\nconst Held := union { empty; number: u32; };\n\n\
                  const take := fn(held: Held) -> u32 {\n    return 1;\n};\n\n\
                  const f := fn(n: u32) -> u32 {\n    return n;\n};\n";
    let database = database_of(source);
    let held = named(&database, "Held");
    let mut taking = Rows::new(&database, &[held]);
    let one = taking.integer(Scalar::U32, 1);
    let mut rows = Rows::new(&database, &[U32]);
    let a = rows.local(U32, true);
    let start = rows.read_local(0);
    let left = rows.read_local(a);
    let wrapped = rows.push(Expression::Error, held);
    let call = rows.call(declared(&database, "take"), &[wrapped], U32);
    let sum = rows.operate(Operation::Add, Scalar::U32, left, call);
    let (place, five) = (rows.place_local(a), rows.integer(Scalar::U32, 5));
    let value = rows.integer(Scalar::U32, 1);
    let block = rows.block(&[Statement::Assign { place, value: five }], Some(value));
    let payload = rows.push(Expression::Block { block, target: None }, U32);
    rows.body.expressions[wrapped as usize] = Expression::Variant { index: 1, payload: Some(payload) };
    let mut written = Written::new(&database);
    written.write(declared(&database, "take"), taking.finish(&[Statement::Return(Some(one))]));
    let statements = [Statement::Let { local: a, value: start }, Statement::Return(Some(sum))];
    written.write(declared(&database, "f"), rows.finish(&statements));
    assert_eq!(number(&run(&written, &database, "f", &[20])), 21);
}

#[test]
fn an_element_steps_by_its_pointee_and_stays_in_its_storage() {
    let source = "scope main;\n\nconst f := fn(n: u32) -> u8 {\n    return 0;\n};\n";
    let database = database_of(source);
    let byte = Type::scalar(Scalar::U8);
    let mut rows = Rows::new(&database, &[U32]);
    let text = rows.text(b"abc", byte.pointer_to(&database, false));
    let n = rows.read_local(0);
    let widen = Intrinsic { operation: Operation::Convert, operand: Scalar::U32, target: Scalar::U64 };
    let index = rows.intrinsic(widen, &[n]);
    let element = rows.push(Expression::Element { pointer: text, index }, byte.pointer_to(&database, false));
    rows.convert(element, byte);
    let mut written = Written::new(&database);
    written.write(declared(&database, "f"), rows.finish(&[Statement::Return(Some(element))]));
    let at = |index| run(&written, &database, "f", &[index]);
    assert_eq!([0, 1, 2, 3].map(|index| number(&at(index))), [97, 98, 99, 0], "a zero byte follows, R-106");
    assert_eq!(cause(&at(4)), Cause::Trap(TrapKind::Memory));
}

#[test]
fn a_wrapping_conversion_keeps_the_low_bits() {
    let source = "scope main;\n\nconst f := fn(n: u32) -> u8 {\n    return 0;\n};\n";
    let database = database_of(source);
    let mut rows = Rows::new(&database, &[U32]);
    let n = rows.read_local(0);
    let wrap = Intrinsic { operation: Operation::ConvertWrap, operand: Scalar::U32, target: Scalar::U8 };
    let low = rows.intrinsic(wrap, &[n]);
    let mut written = Written::new(&database);
    written.write(declared(&database, "f"), rows.finish(&[Statement::Return(Some(low))]));
    let answers = [255, 256, 0x1234].map(|n| number(&run(&written, &database, "f", &[n])));
    assert_eq!(answers, [255, 0, 0x34]);
}

#[test]
fn a_function_value_is_called_and_a_c_function_is_refused() {
    let source = "scope main;\n\nconst f := fn(n: u32) -> u32 {\n    return n;\n};\n\n\
                  const twice := fn(n: u32) -> u32 {\n    return n;\n};\n\n\
                  @c_import(.{ library = \"c\" })\nconst abs: fn(n: u32) -> u32;\n";
    let database = database_of(source);
    let (twice, abs) = (declared(&database, "twice"), declared(&database, "abs"));
    let mut rows = Rows::new(&database, &[U32]);
    let (left, right) = (rows.read_local(0), rows.read_local(0));
    let sum = rows.operate(Operation::Add, Scalar::U32, left, right);
    let twice_body = rows.finish(&[Statement::Return(Some(sum))]);
    for (callee, expected) in [(twice, Ok(42)), (abs, Err(Cause::Unreachable(abs)))] {
        let mut written = number_function(&database, |rows| {
            let index = rows.callee(callee);
            let function = Type::function(&database, &[U32], U32);
            let local = rows.local(function, false);
            let value = rows.push(Expression::Function(index), function);
            let (callee, argument) = (rows.read_local(local), rows.read_local(0));
            let call = rows.call_value(callee, &[argument], U32);
            vec![Statement::Let { local, value }, Statement::Return(Some(call))]
        });
        written.write(twice, twice_body.clone());
        let evaluation = run(&written, &database, "f", &[21]);
        let found = evaluation.outcome.as_ref().map(|_| number(&evaluation)).map_err(|failure| failure.cause);
        assert_eq!(found, expected);
    }
}

const SHARED: &str = "scope main;\n\nconst f := fn(n: u32) -> u32 {\n    return n;\n};\n\n\
                      const slow := fn(n: u32) -> u32 {\n    return n;\n};\n";

/// `f(n)` calls `slow` twenty times, half of them on 0; `slow` takes a thousand back edges.
fn shared(database: &Database) -> Written<'_> {
    let mut rows = Rows::new(database, &[U32]);
    let left = rows.local(U32, true);
    let start = rows.integer(Scalar::U32, 1_000);
    let target = rows.target(Target::Loop { limit: None });
    let (read, zero) = (rows.read_local(left), rows.integer(Scalar::U32, 0));
    let ended = rows.operate(Operation::Equal, Scalar::U32, read, zero);
    let result = rows.read_local(0);
    let done = rows.block(&[Statement::Return(Some(result))], None);
    let go_on = rows.block(&[], None);
    let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, done), (&[Pattern::Any], None, go_on)];
    let switch = rows.switch(ended, &arms, rows.void);
    let place = rows.place_local(left);
    let (read, one) = (rows.read(place), rows.integer(Scalar::U32, 1));
    let less = rows.operate(Operation::Subtract, Scalar::U32, read, one);
    let block = rows.block(&[Statement::Expression(switch), Statement::Assign { place, value: less }], None);
    let repeated = rows.push(Expression::Loop { block, target }, rows.void);
    let slow = rows.finish(&[Statement::Let { local: left, value: start }, Statement::Expression(repeated)]);
    let mut written = number_function(database, |rows| {
        let mut sum = rows.integer(Scalar::U32, 0);
        for index in 0..20 {
            let argument = if index % 2 == 0 { rows.integer(Scalar::U32, 0) } else { rows.read_local(0) };
            let call = rows.call(declared(database, "slow"), &[argument], U32);
            sum = rows.operate(Operation::Add, Scalar::U32, sum, call);
        }
        vec![Statement::Return(Some(sum))]
    });
    written.write(declared(database, "slow"), slow);
    written
}

#[test]
fn a_remembered_call_charges_its_steps_again() {
    let database = database_of(SHARED);
    let written = shared(&database);
    let full = run(&written, &database, "f", &[3]);
    assert_eq!((number(&full), full.steps), (30, 1 + 20 * 1_001), "as if every call had run");
    let slow = declared(&database, "slow");
    // Wherever the budget ends, it ends in the call and at the step it would without the memo.
    for steps in [1, 1_002, 1_003, 5_000, 20_020] {
        let short = run_within(&written, &database, "f", &[3], Limits { steps, ..Limits::BUILD });
        let failure = short.outcome.as_ref().expect_err("a step is missing");
        assert_eq!((failure.cause, short.steps), (Cause::Exceeded(Budget::Steps), steps));
        let inside = (steps - 1) % 1_001 != 0;
        assert_eq!(failure.calls[0].instance == slow, inside, "{steps}");
    }
}

#[test]
fn an_unwritten_local_traps_at_its_read() {
    let database = database_of(NUMBER);
    // The compiler never reads a local without a value, so the read is of storage a body leaves unwritten.
    let written = number_function(&database, |rows| {
        let local = rows.local(U32, true);
        rows.body.locals[local as usize] = Local { local_type: U32, mutable: true, addressed: true };
        let target = rows.target(Target::Block);
        let leave = rows.block(&[Statement::Break { target, value: None }], None);
        let value = rows.push(Expression::Block { block: leave, target: None }, U32);
        let bind = rows.block(&[Statement::Let { local, value }], None);
        let around = rows.push(Expression::Block { block: bind, target: Some(target) }, rows.void);
        let read = rows.read_local(local);
        vec![Statement::Expression(around), Statement::Return(Some(read))]
    });
    // Its storage ended with the block that declares it, which is found first.
    assert_eq!(cause(&run(&written, &database, "f", &[0])), Cause::Trap(TrapKind::Memory));
}

/// A packed storage filled with one bit holds it at every index and zero after the last, R-277, R-280.
#[test]
fn a_filled_storage_of_bits_holds_the_bit_in_every_word() {
    let database = database_of(COUNT);
    let count = declared(&database, "count");
    let word = U64.pointer_to(&database, false);
    for (bit, length, words) in [
        (true, 1, vec![1]),
        (true, 64, vec![u64::MAX]),
        (true, 128, vec![u64::MAX; 2]),
        (true, 130, vec![u64::MAX, u64::MAX, 0b11]),
        (false, 130, vec![0; 3]),
    ] {
        let bits = Type::storage(&database, Type::scalar(Scalar::B1), Type::value(&database, length));
        let mut rows = Rows::new(&database, &[U64, U64]);
        let held = rows.local(bits, false);
        let value = rows.push(Expression::Boolean(bit), Type::scalar(Scalar::B1));
        rows.body.integers.push(u128::from(length));
        let index = rows.body.integers.len() as u32 - 1;
        let filled = rows.push(Expression::Fill { value, count: index }, bits);
        let (pointer, at) = (rows.address_local(&database, held), rows.read_local(0));
        let element = rows.push(Expression::Element { pointer, index: at }, word);
        let place = rows.place(Place::Pointee(element), U64);
        let read = rows.read(place);
        let mut written = Written::new(&database);
        let statements = [Statement::Let { local: held, value: filled }, Statement::Return(Some(read))];
        written.write(count, rows.finish(&statements));
        for (at, expected) in words.into_iter().enumerate() {
            let evaluation = run(&written, &database, "count", &[at as u128, 0]);
            assert_eq!(number(&evaluation), u128::from(expected), "{length} of {bit}, word {at}");
        }
    }
}

/// A `?*u32` is one pointer, `none` the null address, R-254: made, kept in storage, matched and read through.
#[test]
fn a_pointer_that_may_be_absent_is_null_or_its_payload() {
    let database = database_of(NUMBER);
    let written = number_function(&database, |rows| {
        let optional = U32.pointer_to(&database, false);
        let held = rows.local(optional, true);
        rows.body.locals[held as usize] = Local { local_type: optional, mutable: true, addressed: true };
        let none = rows.push(Expression::Variant { index: 0, payload: None }, optional);
        let (n, zero) = (rows.read_local(0), rows.integer(Scalar::U32, 0));
        let is_some = rows.operate(Operation::NotEqual, Scalar::U32, n, zero);
        let payload = rows.address_local(&database, 0);
        rows.convert(payload, optional);
        let some = rows.push(Expression::Variant { index: 1, payload: Some(payload) }, optional);
        let place = rows.place_local(held);
        let then = rows.block(&[Statement::Assign { place, value: some }], None);
        let otherwise = rows.block(&[], None);
        let filled = branch(rows, is_some, then, otherwise);
        let bound = rows.local(optional, false);
        let pointer = rows.read_local(bound);
        let pointee = rows.place(Place::Pointee(pointer), U32);
        let value = rows.read(pointee);
        let found = rows.block(&[], Some(value));
        let absent = rows.integer(Scalar::U32, 99);
        let missing = rows.block(&[], Some(absent));
        let scrutinee = rows.read_local(held);
        let arms: [(&[Pattern], _, _); 2] = [
            (&[Pattern::Variant { index: 1, payload: None }], Some(bound), found),
            (&[Pattern::Variant { index: 0, payload: None }], None, missing),
        ];
        let result = rows.switch(scrutinee, &arms, U32);
        vec![Statement::Let { local: held, value: none }, filled, Statement::Return(Some(result))]
    });
    assert_eq!(number(&run(&written, &database, "f", &[7])), 7);
    assert_eq!(number(&run(&written, &database, "f", &[0])), 99);
}

// ---------------------------------------------------------------------------------------------------- from source

const SOURCE: &str = "scope main;\n\nconst Pair := struct { first: u8; second: u32; };\n\n\
    @c_import(.{ library = \"c\" })\nconst rand: fn() -> s32;\n\n\
    const inner := fn(pair: Pair) -> u32 {\n    return pair.second + 1;\n};\n\n\
    const outer := fn(pair: Pair) -> u32 {\n    let result := inner(pair);\n    return result;\n};\n\n\
    const reaches := fn() -> s32 {\n    return rand();\n};\n\n\
    const broken := fn() -> u32 {\n    return missing;\n};\n\n\
    const calls_broken := fn() -> u32 {\n    return broken();\n};\n\n\
    const awaited := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
    const awaits := fn() -> u32 {\n    let piped := 3 |> awaited;\n    return 3;\n};\n\n\
    const calls_awaits := fn() -> u32 {\n    return awaits();\n};\n";

/// The source beside the checkout's prelude.
fn source_database() -> Database {
    let prelude = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("the prelude reads");
    database_with(SOURCE, &[("core.nl", &prelude)])
}

fn pair(second: u32) -> Value {
    let mut bytes = vec![Some(1), None, None, None];
    bytes.extend(second.to_le_bytes().map(Some));
    let database = source_database();
    let code = database.function_bytecode(declared(&database, "outer"));
    let frontend::interpret::Code::Bytecode(bytecode) = code else { panic!("outer checks clean: {code:?}") };
    arguments_join(&bytecode, &[bytes]).expect("a pair is eight bytes")
}

/// Each label's text with the source it covers, the primary first.
fn labels(database: &Database, name: &str, failure: &Failure) -> (String, Vec<(String, String)>) {
    let FileDiagnostic { file, diagnostic } =
        failure_diagnostic(database, declared(database, name), failure, Code::ArgumentsInvalid)
            .expect("the failure is reported");
    let source = database.text(file).bytes();
    let labels = diagnostic
        .labels
        .iter()
        .map(|label| {
            let covered = &source[label.span.start as usize..label.span.end as usize];
            (label.text.clone(), String::from_utf8_lossy(covered).into_owned())
        })
        .collect();
    (diagnostic.message, labels)
}

#[test]
fn a_checked_function_evaluates_once_and_its_trap_names_the_calls() {
    let database = source_database();
    let outer = declared(&database, "outer");
    let evaluation = database.evaluation(outer, pair(41));
    assert_eq!(evaluation.outcome.as_ref().map(Value::bytes), Ok(&42u32.to_le_bytes()[..]));
    assert_eq!(evaluation.steps, 2);
    let hits = database.cache_hits();
    assert!(std::sync::Arc::ptr_eq(&evaluation, &database.evaluation(outer, pair(41))), "one evaluation, asked twice");
    assert_eq!(database.cache_hits(), hits + 1);

    let trapped = database.evaluation(outer, pair(u32::MAX));
    let failure = trapped.outcome.as_ref().expect_err("the sum does not fit");
    assert_eq!(failure.cause, Cause::Trap(TrapKind::Overflow));
    let (message, labels) = labels(&database, "outer", failure);
    assert_eq!(message, "compile time code traps with `overflow` in `inner`, called by `outer`");
    let expected = [("traps with `overflow`", "+"), ("`outer` calls here", "inner")];
    assert_eq!(labels, expected.map(|(text, covered)| (text.to_owned(), covered.to_owned())));
}

#[test]
fn a_c_function_or_a_function_in_error_ends_the_evaluation() {
    let database = source_database();
    let evaluation = |name| database.evaluation(declared(&database, name), Value::of_bytes(&[]));
    let reaches = evaluation("reaches");
    let failure = reaches.outcome.as_ref().expect_err("rand cannot run while compiling");
    assert_eq!(failure.cause, Cause::Unreachable(declared(&database, "rand")));
    let (message, labels) = labels(&database, "reaches", failure);
    assert_eq!(message, "`rand` cannot run at compile time, called by `reaches`");
    assert_eq!(labels, [("reaches `rand`".to_owned(), "rand".to_owned())]);

    let broken = evaluation("calls_broken");
    let failure = broken.outcome.as_ref().expect_err("broken is in error");
    assert_eq!(failure.cause, Cause::Broken(declared(&database, "broken")));
    let reported = failure_diagnostic(&database, declared(&database, "calls_broken"), failure, Code::NameUnknown);
    assert_eq!(reported, None, "its own diagnostic is the one report, R-380");
}

/// A body that waits for a later phase is no error of the program, so the evaluation names the phase the driver
/// refuses the program with.
#[test]
fn a_function_that_waits_for_a_phase_ends_the_evaluation_with_it() {
    let database = source_database();
    for name in ["awaits", "calls_awaits"] {
        let evaluation = database.evaluation(declared(&database, name), Value::of_bytes(&[]));
        let failure = evaluation.outcome.as_ref().expect_err("the pipe waits for its phase");
        assert_eq!(failure.cause, Cause::Awaits("P6"), "{name}");
        assert_eq!(failure_diagnostic(&database, declared(&database, name), failure, Code::NameUnknown), None);
    }
    assert_eq!(database.phase_awaited(), Some("P6"), "the driver's refusal");
}

const GUARDED: &str = "scope main;

const Sample := union {
    count: u32;
    bound: u32;
    empty;
};

const sample_of := fn(n: u32) -> Sample {
    return switch n {
        case 0 { .empty }
        case 9 { .bound(n) }
        case _ { .count(n) }
    };
};

const guarded := fn(n: u32) -> u32 {
    let mut sample := sample_of(n);
    return switch sample {
        case .count(count) if count > 3 { 100 }
        case .count(count) if let whole := count and whole > 1 { whole * 10 }
        case .count(count) { count }
        case .bound(bound) if let .count(other) := sample_of(bound) { other }
        case .bound(bound) { bound * 2 }
        case .empty { 0 }
    };
};

const clear := fn(place: *mut u32) -> b8 {
    *place = 0;
    return false;
};

const Dead := union {
    never: noreturn;
};

const never_built := fn(dead: Dead, n: u32) -> u32 {
    return switch n {
        case 0 if let .never(value) := dead { 1 }
        case _ { 2 }
    };
};

/// Every round's guard makes storage and fails.
const repeated := fn(n: u32) -> u32 {
    let mut left := n;
    loop {
        switch left {
            case 0 { return 5; }
            case _ if let .bound(other) := sample_of(1) { return other; }
            case _ { left = left - 1; }
        }
    }
};

const overwritten := fn(n: u32) -> u32 {
    let mut value := n;
    return switch value {
        case 0 { 50 }
        case _ if clear(&mut value) { 60 }
        case 7 { 70 }
        case _ { value }
    };
};
";

/// An arm whose guard fails falls to the arms after it, which still match the scrutinee as it was, R-276.
#[test]
fn a_guard_that_fails_falls_to_the_arms_after_it() {
    let prelude = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("the prelude reads");
    let database = database_with(GUARDED, &[("core.nl", &prelude)]);
    let main = database.files()[0];
    assert_eq!(*database.file_diagnostics(main), [], "the program parses");
    assert_eq!(database.file_check_diagnostics(main), [], "the program checks");
    let cases = [
        ("guarded", 5, 100),
        ("guarded", 3, 30),
        ("guarded", 1, 1),
        ("guarded", 9, 18),
        ("guarded", 0, 0),
        ("overwritten", 0, 50),
        ("overwritten", 7, 70),
        ("overwritten", 8, 0),
    ];
    for (name, n, expected) in cases {
        let evaluation = database.evaluation(declared(&database, name), Value::of_bytes(&u32::to_le_bytes(n)));
        assert!(evaluation.outcome.is_ok(), "{name}({n}): {evaluation:?}");
        assert_eq!(number(&evaluation), expected, "{name}({n})");
    }
    let never_built = database.function_bytecode(declared(&database, "never_built"));
    assert!(matches!(never_built, frontend::interpret::Code::Bytecode(_)), "a union without a value: {never_built:?}");
    let bytes_of = |rounds: u32| {
        let evaluation = database.evaluation(declared(&database, "repeated"), Value::of_bytes(&rounds.to_le_bytes()));
        assert_eq!(number(&evaluation), 5);
        evaluation.bytes
    };
    assert_eq!(bytes_of(10), bytes_of(10_000), "a guard that fails gives its storage back");
}

/// `if condition { taken } else { other }`, each a block.
fn branch(rows: &mut Rows, condition: u32, taken: u32, other: u32) -> Statement {
    let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, taken), (&[Pattern::Any], None, other)];
    Statement::Expression(rows.switch(condition, &arms, rows.void))
}

/// `f`, of one `u32` and a `Shape`, its body written by `write` given the types `Pair` and `Shape`.
fn shape_of(write: impl FnOnce(&mut Rows, Instance, [Type; 2]) -> Vec<Statement>, argument: u128) -> Evaluation {
    let database = database_of(&format!("{TYPES}const f := fn(n: u32) -> Shape {{\n    return f(n);\n}};\n"));
    let named = |name| named(&database, name);
    let f = declared(&database, "f");
    let mut rows = Rows::new(&database, &[U32]);
    let statements = write(&mut rows, f, [named("Pair"), named("Shape")]);
    let mut written = Written::new(&database);
    written.write(f, rows.finish(&statements));
    run(&written, &database, "f", &[argument])
}

/// `.pair({ first, second })`.
fn pair_of(rows: &mut Rows, [pair, shape]: [Type; 2], first: u128, second: u32) -> u32 {
    let first = rows.integer(Scalar::U8, first);
    let payload = rows.structure(&[(0, first), (1, second)], pair);
    rows.push(Expression::Variant { index: 2, payload: Some(payload) }, shape)
}

fn block_of(rows: &mut Rows, statements: &[Statement], value: Option<u32>) -> u32 {
    let block = rows.block(statements, value);
    rows.push(Expression::Block { block, target: None }, U32)
}

#[test]
fn a_value_left_half_built_leaves_nothing_in_the_next() {
    let empty = Expression::Variant { index: 0, payload: None };
    let plain = shape_of(|rows, _, [_, shape]| vec![Statement::Return(Some(rows.push(empty, shape)))], 1);
    assert!(plain.outcome.is_ok(), "{plain:?}");
    // `loop { return .pair({ 7, { break } }) } return .empty`.
    let broken = shape_of(
        |rows, _, types| {
            let target = rows.target(Target::Loop { limit: None });
            let leave = block_of(rows, &[Statement::Break { target, value: None }], None);
            let value = pair_of(rows, types, 7, leave);
            let block = rows.block(&[Statement::Return(Some(value))], None);
            let repeated = rows.push(Expression::Loop { block, target }, rows.void);
            let empty = rows.push(empty, types[1]);
            vec![Statement::Expression(repeated), Statement::Return(Some(empty))]
        },
        1,
    );
    assert_eq!(broken.outcome, plain.outcome);
    // `if n == 0 { return .empty } else { return .pair({ 7, { return f(n - 1) } }) }`.
    let called = shape_of(
        |rows, f, types| {
            let (n, zero) = (rows.read_local(0), rows.integer(Scalar::U32, 0));
            let ended = rows.operate(Operation::Equal, Scalar::U32, n, zero);
            let value = rows.push(empty, types[1]);
            let done = rows.block(&[Statement::Return(Some(value))], None);
            let (n, one) = (rows.read_local(0), rows.integer(Scalar::U32, 1));
            let less = rows.operate(Operation::Subtract, Scalar::U32, n, one);
            let again = rows.call(f, &[less], types[1]);
            let leave = block_of(rows, &[Statement::Return(Some(again))], None);
            let value = pair_of(rows, types, 7, leave);
            let go_on = rows.block(&[Statement::Return(Some(value))], None);
            vec![branch(rows, ended, done, go_on)]
        },
        3,
    );
    assert_eq!(called.outcome, plain.outcome);
}

#[test]
fn a_break_that_never_leaves_keeps_the_value_around_it() {
    // `return blk: { .pair({ 7, { loop { if left == 0 { break }
    //     break :blk .pair({ 9, { left = 0; continue } }) } 5 } }) }` over `let mut left = n`.
    let evaluation = shape_of(
        |rows, _, types| {
            let left = rows.local(U32, true);
            let start = rows.read_local(0);
            let outer = rows.target(Target::Block);
            let inner = rows.target(Target::Loop { limit: None });
            let (read, zero) = (rows.read_local(left), rows.integer(Scalar::U32, 0));
            let ended = rows.operate(Operation::Equal, Scalar::U32, read, zero);
            let done = rows.block(&[Statement::Break { target: inner, value: None }], None);
            let (place, zero) = (rows.place_local(left), rows.integer(Scalar::U32, 0));
            let go_on = [Statement::Assign { place, value: zero }, Statement::Continue { target: inner }];
            let go_on = block_of(rows, &go_on, None);
            let nine = pair_of(rows, types, 9, go_on);
            let other = rows.block(&[Statement::Break { target: outer, value: Some(nine) }], None);
            let body = branch(rows, ended, done, other);
            let block = rows.block(&[body], None);
            let repeated = rows.push(Expression::Loop { block, target: inner }, rows.void);
            let five = rows.integer(Scalar::U32, 5);
            let second = block_of(rows, &[Statement::Expression(repeated)], Some(five));
            let seven = pair_of(rows, types, 7, second);
            let block = rows.block(&[], Some(seven));
            let value = rows.push(Expression::Block { block, target: Some(outer) }, types[1]);
            vec![Statement::Let { local: left, value: start }, Statement::Return(Some(value))]
        },
        1,
    );
    let plain = shape_of(
        |rows, _, types| {
            let five = rows.integer(Scalar::U32, 5);
            vec![Statement::Return(Some(pair_of(rows, types, 7, five)))]
        },
        1,
    );
    assert!(plain.outcome.is_ok(), "{plain:?}");
    assert_eq!(evaluation.outcome, plain.outcome);
}

#[test]
fn a_parameter_without_bytes_is_copied() {
    let source = "scope main;\n\nconst Unit := struct { nothing: void; };\n\n\
                  const f := fn(unit: Unit) -> Unit {\n    return unit;\n};\n";
    let database = database_of(source);
    let unit = named(&database, "Unit");
    let mut rows = Rows::new(&database, &[unit]);
    let value = rows.read_local(0);
    let mut written = Written::new(&database);
    written.write(declared(&database, "f"), rows.finish(&[Statement::Return(Some(value))]));
    let evaluation = run(&written, &database, "f", &[0]);
    assert_eq!(evaluation.outcome.as_ref().map(Value::bytes), Ok(&[][..]));
}

#[test]
fn a_result_type_holding_itself_doubled_forty_times_compiles() {
    let mut source = "scope main;\n\nconst T0 := struct { left: u8; right: void; };\n\n".to_owned();
    for depth in 1..=40 {
        let part = depth - 1;
        source.push_str(&format!("const T{depth} := struct {{ left: T{part}; right: T{part}; }};\n\n"));
    }
    source.push_str("const f := fn(value: T40) -> T40 {\n    return value;\n};\n");
    let database = database_of(&source);
    let mut rows = Rows::new(&database, &[named(&database, "T40")]);
    let value = rows.read_local(0);
    let mut written = Written::new(&database);
    let f = declared(&database, "f");
    written.write(f, rows.finish(&[Statement::Return(Some(value))]));
    assert!(written.bytecode(f).expect("the function is written").memoizable);
}

#[test]
fn a_function_given_a_writing_pointer_in_a_union_written_in_place_is_not_memoizable() {
    let memoizable = |payload: &str| {
        let parameter = format!("union {{ a: {payload}; b; }}");
        let source = format!("scope main;\n\nconst f := fn(x: {parameter}) -> u32 {{\n    return 0;\n}};\n");
        let database = database_of(&source);
        let f = declared(&database, "f");
        let signature = database.declaration_signature(f.declaration(&database));
        let parameter_type = signature.function().expect("`f` is a function").parameters[0];
        let mut rows = Rows::new(&database, &[parameter_type]);
        let zero = rows.integer(Scalar::U32, 0);
        let mut written = Written::new(&database);
        written.write(f, rows.finish(&[Statement::Return(Some(zero))]));
        written.bytecode(f).expect("the function is written").memoizable
    };
    assert!(memoizable("u32") && !memoizable("*mut u32"));
}

#[test]
fn a_long_chain_compiles_and_a_deep_one_is_refused() {
    let database = database_of(NUMBER);
    let written = number_function(&database, |rows| {
        let mut sum = rows.read_local(0);
        for _ in 1..100_000 {
            let n = rows.read_local(0);
            sum = rows.operate(Operation::Add, Scalar::U32, sum, n);
        }
        vec![Statement::Return(Some(sum))]
    });
    assert_eq!(number(&run(&written, &database, "f", &[3])), 300_000);
    // A chain of calls nests in Rust's stack, so it ends at a depth instead of the stack's end.
    let work = Arc::new(|()| {
        let database = database_of(NUMBER);
        number_function(&database, |rows| {
            let mut value = rows.read_local(0);
            for _ in 0..100_000 {
                value = rows.call(declared(&database, "f"), &[value], U32);
            }
            vec![Statement::Return(Some(value))]
        });
    });
    let refused = catch_unwind(|| map(&ThreadExecutor::new(2), vec![()], work)).map(|_| ());
    let refused = refused.expect_err("the chain is too deep");
    assert_eq!(refused.downcast_ref(), Some(&NotSupported("P3")));
}

#[test]
fn a_remembered_call_counts_the_literals_it_read_once() {
    let database = database_of(SHARED);
    let byte = Type::scalar(Scalar::U8);
    let run_twice = |second: u128| {
        let mut rows = Rows::new(&database, &[U32]);
        let left = rows.local(U32, true);
        let start = rows.integer(Scalar::U32, 1_000);
        let read = Statement::Expression(rows.text(&[b'x'; 5_000], byte.pointer_to(&database, false)));
        let target = rows.target(Target::Loop { limit: None });
        let (value, zero) = (rows.read_local(left), rows.integer(Scalar::U32, 0));
        let ended = rows.operate(Operation::Equal, Scalar::U32, value, zero);
        let result = rows.read_local(0);
        let done = rows.block(&[Statement::Return(Some(result))], None);
        let go_on = rows.block(&[], None);
        let leave = branch(&mut rows, ended, done, go_on);
        let place = rows.place_local(left);
        let (value, one) = (rows.read(place), rows.integer(Scalar::U32, 1));
        let less = rows.operate(Operation::Subtract, Scalar::U32, value, one);
        let block = rows.block(&[leave, Statement::Assign { place, value: less }], None);
        let repeated = rows.push(Expression::Loop { block, target }, rows.void);
        let slow = rows.finish(&[Statement::Let { local: left, value: start }, read, Statement::Expression(repeated)]);
        let mut rows = Rows::new(&database, &[U32]);
        let calls = [0, second].map(|argument| {
            let argument = rows.integer(Scalar::U32, argument);
            rows.call(declared(&database, "slow"), &[argument], U32)
        });
        let sum = rows.operate(Operation::Add, Scalar::U32, calls[0], calls[1]);
        let mut written = Written::new(&database);
        written.write(declared(&database, "f"), rows.finish(&[Statement::Return(Some(sum))]));
        written.write(declared(&database, "slow"), slow);
        run(&written, &database, "f", &[0])
    };
    let (remembered, run_again) = (run_twice(0), run_twice(1));
    assert_eq!((number(&remembered), number(&run_again)), (0, 1));
    assert_eq!((remembered.steps, remembered.bytes), (run_again.steps, run_again.bytes), "the memo changes no count");
}

#[test]
fn a_self_call_whose_argument_runs_statements_takes_the_frame() {
    let database = database_of(NUMBER);
    // `if n == 0 { return 1 } return f({ let m = n - 1; m })`, and with `addressed` a pointer to `m` is made too.
    let body = |addressed: bool| {
        number_function(&database, |rows| {
            let local = rows.local(U32, false);
            let (n, zero) = (rows.read_local(0), rows.integer(Scalar::U32, 0));
            let ended = rows.operate(Operation::Equal, Scalar::U32, n, zero);
            let one = rows.integer(Scalar::U32, 1);
            let done = rows.block(&[Statement::Return(Some(one))], None);
            let go_on = rows.block(&[], None);
            let leave = branch(rows, ended, done, go_on);
            let (n, one) = (rows.read_local(0), rows.integer(Scalar::U32, 1));
            let value = rows.operate(Operation::Subtract, Scalar::U32, n, one);
            let mut statements = vec![Statement::Let { local, value }];
            if addressed {
                statements.push(Statement::Expression(rows.address_local(&database, local)));
            }
            let m = rows.read_local(local);
            let argument = block_of(rows, &statements, Some(m));
            let call = rows.call(declared(&database, "f"), &[argument], U32);
            vec![leave, Statement::Return(Some(call))]
        })
    };
    for addressed in [false, true] {
        let written = body(addressed);
        assert_eq!(number(&run(&written, &database, "f", &[1_000])), 1);
        assert_eq!(opcodes(&written, declared(&database, "f")).contains(&Opcode::TailCall), !addressed);
    }
}

#[test]
fn an_evaluation_that_ends_reports_no_more_bytes_than_its_budget() {
    let source = "scope main;\n\nconst f := fn(n: u32) -> u32 {\n    return n;\n};\n\n\
                  const Pair := struct { first: u64; second: u64; };\n";
    let database = database_of(source);
    let pair = named(&database, "Pair");
    // A block holds a `Pair` and ends, then a literal is read.
    let written = number_function(&database, |rows| {
        let local = rows.local(pair, false);
        let (first, second) = (rows.integer(Scalar::U64, 1), rows.integer(Scalar::U64, 2));
        let value = rows.structure(&[(0, first), (1, second)], pair);
        let scoped = block_of(rows, &[Statement::Let { local, value }], None);
        let text = rows.text(b"four", Type::scalar(Scalar::U8).pointer_to(&database, false));
        let result = rows.read_local(0);
        vec![Statement::Expression(scoped), Statement::Expression(text), Statement::Return(Some(result))]
    });
    let full = run(&written, &database, "f", &[1]);
    let within = |bytes| run_within(&written, &database, "f", &[1], Limits { bytes, ..Limits::BUILD });
    assert_eq!(within(full.bytes), full);
    assert_eq!(cause(&within(full.bytes - 1)), Cause::Exceeded(Budget::Bytes));
}

const OVER_STD: &str = "scope main;

const meta := scope \"std/meta\";

const Sample := union {
    empty;
    count: u32;
    pair: Pair;
};

const Pair := struct {
    first: u32;
    second: u32;
};

const LIMIT: u32 = 7;

const largest := fn(values: Slice(*$T)) -> T requires T: Integer {
    let mut found := values[0];
    for value in values[1..] {
        if *value > found { found = *value; }
    }
    return found;
};

const sliced := fn(n: u32) -> u32 {
    let mut values: u32[4] = meta.storage_literal(u32[4], .{
        items = meta.storage_literal(meta.storage(u32, 4), .{ 3, n, 5, 1 })
    });
    for index in 0..4 { values[index] += 1; }
    values[3] = 6;
    return largest(values[1..]);
};

const looped := fn(n: u32) -> u32 {
    let mut sum: u32 = 0;
    for:rows row in 1..=n {
        for column in 1..=n {
            if column > row { continue rows; }
            if row * column > 12 { break rows; }
            sum += row * column;
        }
    }
    let mut left := n;
    while left > 0 and not (left == 2) { left -= 1; }
    return sum * 10 + left;
};

const packed := fn(n: u32) -> u32 {
    let mut flags: b1[3] = meta.storage_literal(b1[3], .{
        items = meta.storage_literal(meta.storage(b1, 3), .{ true, false, true })
    });
    switch flags[n] {
        case true { flags[n] = false; }
        case false { flags[n] = true; }
    }
    let mut bits: u32 = 0;
    for index in 0..3 {
        bits *= 2;
        switch flags[index] {
            case true { bits += 1; }
            case false {}
        }
    }
    return bits;
};

const guarded := fn(n: u32) -> u32 {
    let mut seen := n;
    let sample: Sample = if n < 5 { .count(n) } else { .pair(.{ first = n, second = 2 }) };
    return switch sample {
        case .count(count) if count > 3 { 100 }
        case .count(count) if let whole := count and whole > 1 { seen = whole; seen * 10 }
        case .count(count) { count }
        case .pair(pair) if pair.first == LIMIT { pair.second }
        case .pair(pair) { pair.first * pair.second }
        case .empty { 0 }
    };
};

// Reaches a type that reaches a larger one, without end.
const Growing := struct(T: type) {
    next: *Growing(*T);
};

const growing_ignored := fn(_: *Growing(u32), n: u32) -> u32 {
    return n;
};

const grown := fn(n: u32) -> u32 {
    return growing_ignored(meta.dangling(*Growing(u32)), n);
};

const Holder := struct(T: type) {
    target: *mut T;
};

// Long enough to be remembered, had it no pointer to write through.
const count_up := fn(holder: Holder(u32)) -> u32 {
    let mut rounds: u32 = 0;
    for _ in 0..300 { rounds += 1; }
    *holder.target += 1;
    return rounds;
};

const counted := fn(n: u32) -> u32 {
    let mut count := n;
    let rounds := count_up(.{ target = &mut count }) + count_up(.{ target = &mut count });
    return rounds + count;
};

const outside := fn(n: u32) -> u32 {
    let values: u32[2] = meta.storage_literal(u32[2], .{
        items = meta.storage_literal(meta.storage(u32, 2), .{ 3, 4 })
    });
    return values[n];
};
";

/// Generic functions, `for`, `while`, `and`, slices, arrays, packed bits, guards and the bounds trap of `std` evaluate
/// as the program's own rows say, R-070, each through its query.
#[test]
fn functions_over_std_evaluate() {
    let files = ["core.nl", "meta.nl"].map(|name| {
        let text =
            RealFileSystem::new().read(&Path::new("lib").join(library_path(name))).expect("the file of `std` reads");
        (name, text)
    });
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (*name, text.as_slice())).collect();
    let database = database_with(OVER_STD, &files);
    let main = database.files()[0];
    assert_eq!(database.file_check_diagnostics(main), [], "the program checks");
    let evaluated =
        |name: &str, n: u32| database.evaluation(declared(&database, name), Value::of_bytes(&n.to_le_bytes()));
    let cases = [
        ("sliced", 9, 10),
        ("sliced", 2, 6),
        // 1, 2 + 4, 3 + 6 + 9, 4 + 8 + 12, then 16 ends the rows: 5 rows would start at 5.
        ("looped", 4, 492),
        ("looped", 1, 10),
        ("packed", 0, 0b001),
        ("packed", 1, 0b111),
        ("guarded", 4, 100),
        ("guarded", 3, 30),
        ("guarded", 1, 1),
        ("guarded", 7, 2),
        ("guarded", 6, 12),
        ("outside", 1, 4),
        // The second call writes through the pointer a generic struct holds as the first does.
        ("counted", 5, 607),
        ("grown", 4, 4),
    ];
    for (name, n, expected) in cases {
        assert_eq!(number(&evaluated(name, n)), expected, "{name}({n})");
    }
    assert_eq!(cause(&evaluated("outside", 2)), Cause::Trap(TrapKind::Bounds));
}
