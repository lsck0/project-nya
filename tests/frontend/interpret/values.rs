//! Vectors, matrices and `defer` evaluated from source, R-045, R-056: what a program's own rows give, read as bytes.

use std::path::Path;

use frontend::database::Database;
use frontend::diagnostic::Code;
use frontend::interpret::{Cause, Evaluation, Object, Value, failure_diagnostic};
use frontend::lang::TrapKind;
use fuzz::checkout::library_path;
use fuzz::generate_body::{database_with, declared};
use harness::sim::{FileSystem, RealFileSystem};

const SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

const Point := struct {
    x: u32 = 3;
    y: u8 = 4;
};

const Cell := struct {
    small: u8;
    large: u32;
    more: u8[7];
};

const Way := enum s16 {
    back = -2;
    still = 0;
    onward;
};

const enum_values := fn(n: u32) -> u32 {
    let mut sum := n;
    for way in meta.values(Way) {
        let value: Way = way;
        let digit: u32 = switch value { case .back: { 1 }; case .still: { 2 }; case .onward: { 3 }; };
        sum = sum * 10 + digit;
    }
    return sum;
};

const enum_from_integers := fn(n: s16) -> u32 {
    return switch Way.from_value(n) {
        case .some(way): { if way == .back { 1 } else { 2 } };
        case .none: { 3 };
    };
};

const zeroed := fn(n: u32) -> Cell[3] {
    return meta.zero(Cell[3]);
};

const written_cells := fn(n: u32) -> Cell[3] {
    let cell := Cell.{ small = 0, large = 0, more = .{ 0, 0, 0, 0, 0, 0, 0 } };
    return .{ cell, cell, cell };
};

const Nested := struct {
    first: Cell;
    turn: f32x3;
    basis: f32x3x3;
    second: Cell;
};

const zeroed_nested := fn(n: u32) -> Nested {
    return meta.zero(Nested);
};

const written_nested := fn(n: u32) -> Nested {
    let cell := Cell.{ small = 0, large = 0, more = .{ 0, 0, 0, 0, 0, 0, 0 } };
    let row := f32x3.{ 0.0, 0.0, 0.0 };
    return .{ first = cell, turn = row, basis = f32x3x3.{ row, row, row }, second = cell };
};

const zero_lanes := fn(n: u32) -> u32 {
    let v := meta.zero(s32x3);
    let one: u32 = if v == s32x3.{ 0, 0, 0 } { 1 } else { 0 };
    return meta.zero(u32) + one;
};

const filled := fn(n: u32) -> u32 {
    let points := meta.default(Point[5]);
    let mut sum := n;
    for point in points { sum = sum * 2 + point.x + u32.(point.y); }
    return sum;
};

const reversed := fn(k: f32) -> f32x3 {
    let mut v: f32x3 = .{ k, 2, 3 };
    v.zyx = v;
    return v;
};

const reversed_through := fn(k: f32) -> f32x3 {
    let mut v: f32x3 = .{ k, 2, 3 };
    let p := &mut v;
    v.zyx = *p;
    return v;
};

const swizzled := fn(k: f32) -> f32x4 {
    let mut v: f32x4 = .{ k, 2, 3, 4 };
    v.wzyx.xy = v.xy;
    v[1] += 10;
    return v;
};

const three := fn(k: f32) -> f32x3 {
    let pair: f32x2 = .{ 1, k };
    let v: f32x3 = .{ pair.yx, 3 };
    return 2 * v + v * k - -v;
};

const matrix := fn(k: f32) -> f32x3x3 {
    return .{ k, 2, 3, 4, 5, 6, 7, 8, 10 };
};

const columns := fn(k: f32) -> f32x3 {
    let mut m := matrix(k);
    m[2] = m[0] + m[2];
    return (matrix(k) * m) * f32x3.{ 1, 0.5, 2 };
};

const rows := fn(k: f32) -> f32x3 {
    return f32x3.{ 1, 0.5, 2 } * matrix(k);
};

const scaled := fn(k: f32) -> f32x3x3 {
    return 2 * matrix(k) - matrix(1) * k;
};

const same := fn(k: f32) -> b8 {
    return matrix(k) == matrix(1) and f32x2.{ k, 2 } == .{ 1, 2 };
};

const differs := fn(k: f32) -> b8 {
    return matrix(k) != matrix(1);
};

const element := fn(at: s32) -> f32 {
    let v: f32x3 = .{ 5, 6, 7 };
    return v[at];
};

const cleared := fn(v: *mut f32x4) -> f32x4 {
    *v = .{ 0, 0, 0, 0 };
    return .{ 1, 1, 1, 1 };
};

const ordered := fn(k: f32) -> f32x4 {
    let mut v: f32x4 = .{ k, 2, 3, 4 };
    return v + cleared(&mut v);
};

const doubled := fn(n: s32) -> s32x4 {
    let v: s32x4 = .{ 1, 2, n, n };
    return v + v;
};

const push := fn(trace: *mut u32, digit: u32) {
    *trace = *trace * 10 + digit;
};

const exits := fn(trace: *mut u32, n: u32) -> ?u32 {
    defer push(trace, 1);
    defer(.error) push(trace, 2);
    defer(.success) push(trace, 3);
    if n == 0 { return .none; }
    for index in 0..3 {
        defer { push(trace, 4); push(trace, 5); }
        defer(.error) push(trace, 6);
        if index == 1 and n == 1 { break; }
        if index == 0 and n == 2 { continue; }
        if index == 1 and n == 2 { return .none; }
        push(trace, 7);
    }
    return .some(n);
};

const traced := fn(n: u32) -> u32 {
    let mut trace: u32 = 0;
    let ignored := exits(&mut trace, n);
    return trace;
};

const kept := fn(n: u32) -> u32 {
    let mut x := n;
    x = block:doubled { defer x += 1; break doubled x * 2; };
    return x;
};

const pointed := fn(n: u32) -> u32 {
    let mut total: u32 = 0;
    block:inner {
        let first := n;
        let mut last := &first;
        defer total = *last;
        let second := n + 1;
        last = &second;
    }
    return total;
};

const returned := fn(n: u32) -> u32 {
    let mut x := n;
    defer x = 100;
    defer { defer x += 7; x *= 2; }
    return x;
};

const looped := fn(n: u32) -> u32 {
    let mut trace: u32 = 0;
    for round in 0..2 {
        defer {
            let mut index: u32 = 0;
            loop {
                index += 1;
                if index == 2 { continue; }
                if index > n { break; }
                push(&mut trace, index);
            }
            push(&mut trace, 8);
        }
        if round == 0 { continue; }
        push(&mut trace, 7);
    }
    return trace;
};
";

fn database() -> Database {
    database_of(SOURCE)
}

fn database_of(source: &str) -> Database {
    let files = ["core.nl", "meta.nl"].map(|name| {
        let text =
            RealFileSystem::new().read(&Path::new("lib").join(library_path(name))).expect("the file of `std` reads");
        (name, text)
    });
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (*name, text.as_slice())).collect();
    let database = database_with(source, &files);
    let main = database.files()[0];
    assert_eq!(*database.file_diagnostics(main), [], "the program parses");
    assert_eq!(database.file_check_diagnostics(main), [], "the program checks");
    database
}

fn run(database: &Database, name: &str, argument: [u8; 4]) -> std::sync::Arc<Evaluation> {
    database.evaluation(declared(database, name), Value::of_bytes(&argument))
}

/// A result's bytes as `f32`s, the zero after a third lane among them.
fn floats(database: &Database, name: &str, argument: f32) -> Vec<f32> {
    let evaluation = run(database, name, argument.to_le_bytes());
    let value = evaluation.outcome.as_ref().unwrap_or_else(|failure| panic!("{name}: {failure:?}"));
    value.bytes().as_chunks().0.iter().map(|&bytes| f32::from_le_bytes(bytes)).collect()
}

fn number(evaluation: &Evaluation) -> u32 {
    let value = evaluation.outcome.as_ref().unwrap_or_else(|failure| panic!("{failure:?}"));
    value.bytes().iter().rev().fold(0, |number, &byte| number << 8 | u32::from(byte))
}

#[test]
fn vectors_and_matrices_evaluate_lane_by_lane() {
    let database = database();
    assert_eq!(floats(&database, "swizzled", 1.0), [1.0, 12.0, 2.0, 1.0]);
    // `v` is (k, 1, 3): 2v + kv + v.
    assert_eq!(floats(&database, "three", 2.0), [10.0, 5.0, 15.0, 0.0]);
    let matrix = [[3.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 10.0f32]];
    let vector = [1.0, 0.5, 2.0f32];
    // A row vector times the matrix is its dot product with each column.
    let mut expected =
        matrix.map(|column| column[0] * vector[0] + column[1] * vector[1] + column[2] * vector[2]).to_vec();
    expected.push(0.0);
    assert_eq!(floats(&database, "rows", 3.0), expected);
    let apply = |left: [[f32; 3]; 3], right: [f32; 3]| {
        [0, 1, 2].map(|row| left[0][row] * right[0] + left[1][row] * right[1] + left[2][row] * right[2])
    };
    let mut other = matrix;
    other[2] = [0, 1, 2].map(|row| matrix[0][row] + matrix[2][row]);
    let mut expected = apply(other.map(|column| apply(matrix, column)), vector).to_vec();
    expected.push(0.0);
    assert_eq!(floats(&database, "columns", 3.0), expected);
    let scaled = floats(&database, "scaled", 3.0);
    let one = [[1.0, 2.0, 3.0], matrix[1], matrix[2]];
    for (at, &found) in scaled.iter().enumerate() {
        let expected = if at % 4 == 3 { 0.0 } else { 2.0 * matrix[at / 4][at % 4] - one[at / 4][at % 4] * 3.0 };
        assert_eq!(found, expected, "lane {at}");
    }
    assert_eq!(floats(&database, "ordered", 1.0), [2.0, 3.0, 4.0, 5.0], "the left operand is read first");
    for (k, same) in [(1.0f32, 1), (2.0, 0)] {
        assert_eq!(number(&run(&database, "same", k.to_le_bytes())), same);
        assert_eq!(number(&run(&database, "differs", k.to_le_bytes())), 1 - same);
    }
}

/// The value is read whole before the first lane is written, R-326.
#[test]
fn a_swizzle_of_a_vector_written_from_itself_reads_it_first() {
    let database = database();
    for name in ["reversed", "reversed_through"] {
        assert_eq!(floats(&database, name, 1.0), [3.0, 2.0, 1.0, 0.0], "{name}");
    }
}

#[test]
fn enum_values_and_the_enum_of_an_integer_evaluate() {
    let database = database();
    assert_eq!(number(&run(&database, "enum_values", 4u32.to_le_bytes())), 4123);
    for (integer, expected) in [(-2i16, 1), (1, 2), (-1, 3), (i16::MIN, 3)] {
        let argument = Value::of_bytes(&integer.to_le_bytes());
        let evaluation = database.evaluation(declared(&database, "enum_from_integers"), argument);
        assert_eq!(number(&evaluation), expected, "{integer}");
    }
}

#[test]
fn a_zero_equals_the_literal_of_its_parts_and_a_default_fills_an_array() {
    let database = database();
    let mut cells = Object::unwritten(48);
    for cell in [0, 16, 32] {
        cells.mark(cell, cell + 1, true);
        cells.mark(cell + 4, cell + 15, true);
    }
    let evaluation = run(&database, "zeroed", [0; 4]);
    assert_eq!(evaluation.outcome.as_ref(), Ok(&Value::new(vec![cells])), "padding is zero and unwritten");
    let symbol = |_| panic!("a zero holds no function");
    for (zeroed, written) in [("zeroed", "written_cells"), ("zeroed_nested", "written_nested")] {
        let [zeroed, written] =
            [zeroed, written].map(|name| run(&database, name, [0; 4]).outcome.clone().expect("a value"));
        assert_eq!(zeroed, written);
        assert_eq!(zeroed.encode(symbol), written.encode(symbol));
    }
    assert_eq!(number(&run(&database, "zero_lanes", [0; 4])), 1);
    // 7 five times over: 7 * (2^5 - 1), and `n` shifted by five.
    assert_eq!(number(&run(&database, "filled", 1u32.to_le_bytes())), 7 * 31 + 32);
}

#[test]
fn a_lane_traps_past_its_vector_and_an_overflow_names_the_first() {
    let database = database();
    assert_eq!(floats(&database, "element", f32::from_bits(2)), [7.0]);
    for at in [3i32, -1] {
        let evaluation = run(&database, "element", at.to_le_bytes());
        let failure = evaluation.outcome.as_ref().expect_err("the vector has three lanes");
        assert_eq!((failure.cause, failure.lane), (Cause::Trap(TrapKind::Bounds), None));
    }
    let evaluation = run(&database, "doubled", i32::MAX.to_le_bytes());
    let failure = evaluation.outcome.as_ref().expect_err("the sum does not fit");
    assert_eq!((failure.cause, failure.lane), (Cause::Trap(TrapKind::Overflow), Some(2)));
    let reported = failure_diagnostic(&database, declared(&database, "doubled"), failure, Code::ArgumentsInvalid)
        .expect("a trap is reported");
    assert_eq!(reported.diagnostic.message, "compile time code traps with `overflow` at lane 2 in `doubled`");
}

#[test]
fn a_deferred_block_runs_at_every_exit_it_asks_for() {
    let database = database();
    for (name, n, expected) in [
        ("traced", 0, 21),
        // 7 and 45 of the first round, 45 at the `break`, then the clean exit.
        ("traced", 1, 7_454_531),
        // 45 at the `continue`, then the failure leaves the loop and the function.
        ("traced", 2, 4_564_521),
        ("kept", 5, 10),
        ("pointed", 5, 6),
        ("returned", 5, 5),
        // The jumps of a loop inside the deferred block stay in it, and what follows the loop runs: once at the
        // `continue` of the loop around it and once at that loop's end.
        ("looped", 0, 878),
        ("looped", 1, 18_718),
        ("looped", 3, 1_387_138),
    ] {
        let evaluation = run(&database, name, u32::to_le_bytes(n));
        assert_eq!(number(&evaluation), expected, "{name}({n})");
    }
    // 74574574531 passes `u32`, so a push of a deferred block traps.
    let evaluation = run(&database, "traced", u32::to_le_bytes(3));
    let failure = evaluation.outcome.as_ref().expect_err("eleven digits do not fit");
    assert_eq!(failure.cause, Cause::Trap(TrapKind::Overflow));
}

const CLOSURES: &str = "scope main;

const Entry := struct { weight: u32; step: fn(u32) -> u32; };

const twice := fn(n: u32) -> u32 { return n * 2; };

const applied := fn(step: fn(u32) -> u32, n: u32) -> u32 { return step(n); };

const each := fn(visit: fn(u32)) {
    visit(3);
    visit(4);
};

const each_known := fn($visit: fn(u32)) {
    visit(3);
    visit(4);
};

const named := fn(n: u32) -> u32 {
    let entry := Entry.{ weight = 5, step = twice };
    let step := fn(value: u32) -> u32 { return value + 1; };
    return entry.step(n) * 100 + applied(step, entry.weight);
};

const read := fn(n: u32) -> u32 {
    let scale := n + 1;
    return applied(fn[n, scale](value: u32) -> u32 { return value * scale - n; }, 10);
};

const written := fn(n: u32) -> u32 {
    let mut total: u32 = 0;
    each(fn[n, mut total](value: u32) { total = total * 10 + value * n; });
    each_known(fn[n, mut total](value: u32) { total = total * 10 + value + n; });
    return total;
};

const nested := fn(n: u32) -> u32 {
    let mut total: u32 = n;
    each(fn[mut total](outer: u32) {
        each(fn[outer, mut total](inner: u32) { total += outer * inner; });
    });
    return total;
};

const passed_on := fn(n: u32) -> u32 {
    let step := twice;
    return applied(fn[step, n](value: u32) -> u32 { return step(value) + n; }, 7);
};

const addressed := fn(n: u32) -> u32 {
    return applied(fn[n](value: u32) -> u32 {
        let place := &value;
        return *place * 10 + n;
    }, 4);
};

const in_loop := fn(n: u32) -> u32 {
    let mut total: u32 = 0;
    for round in 0..n {
        total = total * 10 + applied(fn[round](value: u32) -> u32 { return value + round; }, 1);
    }
    return total;
};

const deferred := fn(n: u32) -> u32 {
    let mut total: u32 = n;
    let rounds: u32 = 2;
    for round in 0..rounds {
        defer each(fn[round, mut total](value: u32) { total += value + round; });
        if round == 0 { continue; }
        total *= 10;
    }
    return total;
};

const repeated := fn(visit: fn(u32), count: u32) -> u32 {
    for index in 0..count { visit(1); }
    return count;
};

const called_again := fn(n: u32) -> u32 {
    let mut total: u32 = 0;
    let rounds: u32 = 2;
    for round in 0..rounds {
        repeated(fn[mut total](value: u32) { total += value; }, n);
    }
    return total;
};
";

/// A function value is the address of its code and of its environment, R-053: a function without captures ignores the
/// environment, and one with captures reads and writes the locals of the call that made it.
#[test]
fn a_function_value_calls_its_code_with_its_environment() {
    let database = database_of(CLOSURES);
    for (name, n, expected) in [
        ("named", 4, 806),
        ("read", 2, 28),
        ("written", 2, 6_856),
        ("nested", 1, 50),
        ("passed_on", 5, 19),
        ("addressed", 3, 43),
        // Each round makes its own environment, which lives as long as the statement that calls.
        ("in_loop", 3, 123),
        // 3 and 4 at the `continue`, then ten times 8 with 4 and 5.
        ("deferred", 1, 89),
        // The second call of `repeated` begins in the state the first one, long enough to be remembered, ended in, by
        // which a result is remembered: 300 if it were, as the second one would write nothing.
        ("called_again", 300, 600),
    ] {
        let evaluation = run(&database, name, u32::to_le_bytes(n));
        assert_eq!(number(&evaluation), expected, "{name}({n})");
    }
}

/// An arm without braces gives its value, and a name for the whole is the matched value, R-046, R-212.
#[test]
fn r212_short_arms_and_names_for_the_whole_evaluate() {
    let database = database_of(
        "scope main;\n\nconst Found := union {\n    one: u32;\n    other: u32;\n    missing;\n};\n\n\
         const total := fn(found: Found) -> u32 {\n    return switch found {\n        case .one(value): value;\n        \
         case .other(value): { value * 10 };\n        case .missing: 7;\n    };\n};\n\n\
         const kept := fn(found: Found) -> Found {\n    return switch found {\n        \
         case whole @ .one(value) if value > 3: whole;\n        case .one(value): .other(value);\n        \
         case whole @ .other(_), whole @ .missing: whole;\n    };\n};\n\n\
         const answer := fn(value: u32) -> u32 {\n    let small: u32 = switch value {\n        case few @ 3: few + 1;\n        \
         case _: 0;\n    };\n    \
         return total(kept(.one(value))) * 1000 + total(kept(.other(1))) * 10 + total(kept(.missing)) + small;\n};\n",
    );
    assert_eq!(number(&run(&database, "answer", 3u32.to_le_bytes())), 30_000 + 100 + 7 + 4);
    assert_eq!(number(&run(&database, "answer", 5u32.to_le_bytes())), 5_000 + 100 + 7);
}

#[test]
fn r275_a_short_if_leaves_in_a_compile_time_run() {
    let database = database_of(
        "scope main;\n\nconst found := fn(value: u32) -> ?u32 {\n    if value > 9: return .none;\n    return .some(value);\n};\n\n\
         const answer := fn(value: u32) -> u32 {\n    let mut sum: u32 = 0;\n    loop limit none {\n        \
         sum += 1;\n        if sum == 2: continue;\n        if sum > 5: break;\n    }\n    \
         if value != 3 and let .some(kept) := found(value): return kept * 100 + sum;\n    \
         if let .none := found(value): return 7;\n    return sum;\n};\n",
    );
    for (value, expected) in [(2u32, 206), (3, 6), (12, 7)] {
        assert_eq!(number(&run(&database, "answer", value.to_le_bytes())), expected, "{value}");
    }
}

/// `limit _` in an operator's name is the whole clause, R-067, so a word follows it there as in a use.
#[test]
fn r270_a_word_behind_a_limit_goes_on_with_a_form_in_a_compile_time_run() {
    let database = database_of(
        r#"scope main;

const meta := scope "std/meta";

const (retry _ limit _ otherwise _) := fn($value: meta.Code, $bound: meta.Limit, $other: meta.Code) -> meta.Code {
    return quote {
        block:tried {
            let mut passes: u32 = 0;
            loop limit $bound {
                if passes == 2 {
                    break tried $other;
                }
                passes += 1;
                if let .some(reading) := $value {
                    break tried reading;
                }
            }
        }
    };
};

const found := fn(value: u32) -> ?u32 {
    if value > 9 {
        return .none;
    }
    return .some(value);
};

const answer := fn(value: u32) -> u32 {
    return retry found(value) limit iterations 3 otherwise 70;
};
"#,
    );
    for (value, expected) in [(2u32, 2), (12, 70)] {
        assert_eq!(number(&run(&database, "answer", value.to_le_bytes())), expected, "{value}");
    }
}
