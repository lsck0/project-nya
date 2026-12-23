//! The shifts in the interpreter over the edge-value corpus, R-116, R-045: every unsigned type's edge values by every
//! count below and at its width, high bits set among them, by counts of every other unsigned type, and lane by lane.
//! The expected value comes from the host's 128-bit integers; `tests/backend/lower/scalars.rs` runs the same corpus
//! through the `debug` build.

use std::path::Path;

use fuzz::executors::{Call, Executor, Outcome, RunOptions, Value, calls_run};
use harness::sim::Platform;

/// The unsigned types and their widths in bits.
const UNSIGNED: &[(&str, u32)] = &[("u8", 8), ("u16", 16), ("u32", 32), ("u64", 64), ("u128", 128)];

const INTERPRETER: RunOptions = RunOptions { executor: Executor::Interpreter, budgets: None, planted: None };

fn mask(bits: u32) -> u128 {
    u128::MAX >> (128 - bits)
}

fn value(type_name: &str, bits: u32, number: u128) -> Value {
    Value { type_name: type_name.to_owned(), bytes: number.to_le_bytes()[..(bits / 8) as usize].to_vec() }
}

/// What `number symbol count` gives in a type of `bits` bits.
fn shifted(symbol: &str, bits: u32, number: u128, count: u128) -> Option<u128> {
    if count >= u128::from(bits) {
        return None;
    }
    Some(if symbol == "<<" { number << count & mask(bits) } else { number >> count })
}

/// The outcomes of `calls` over the functions of `source`, a program named `name`.
fn interpreted(name: &str, source: &str, calls: &[Call]) -> Vec<Outcome> {
    let platform = Platform::real();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shifts");
    let path = directory.join(format!("{name}.nl"));
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    calls_run(&platform, &path, &INTERPRETER, calls).unwrap_or_else(|error| panic!("{name}: {error}"))
}

#[test]
fn the_interpreter_shifts_every_edge_value_by_every_count() {
    let mut source = "scope main;\n".to_owned();
    let mut calls = Vec::new();
    let mut expected = Vec::new();
    for &(value_name, value_bits) in UNSIGNED {
        for &(count_name, count_bits) in UNSIGNED {
            // Every count of the value's own type, and of another the ones around the width and its largest.
            let width = u128::from(value_bits);
            let mut counts: Vec<u128> = match value_name == count_name {
                true => (0..=width).collect(),
                false => vec![0, 1, width - 1, width],
            };
            counts.push(mask(count_bits));
            for (verb, symbol) in [("left", "<<"), ("right", ">>")] {
                let function = format!("{verb}_{value_name}_{count_name}");
                source.push_str(&format!(
                    "\nconst {function} := fn(value: {value_name}, count: {count_name}) -> {value_name} {{\n    \
                     return value {symbol} count;\n}};\n"
                ));
                let high = 1u128 << (value_bits - 1);
                for number in [0, 1, width, high, high | 1, mask(value_bits)] {
                    for &count in &counts {
                        let arguments =
                            vec![value(value_name, value_bits, number), value(count_name, count_bits, count)];
                        calls.push(Call { function: function.clone(), arguments });
                        expected.push(match shifted(symbol, value_bits, number, count) {
                            Some(bits) => Outcome::Returned(value(value_name, value_bits, bits)),
                            None => Outcome::Trapped("shift".to_owned()),
                        });
                    }
                }
            }
        }
    }
    let outcomes = interpreted("scalars", &source, &calls);
    let wrong: Vec<String> = calls
        .iter()
        .zip(outcomes.iter().zip(&expected))
        .filter(|(_, (outcome, expected))| outcome != expected)
        .map(|(call, (outcome, expected))| format!("{call:?}: {outcome:?}, not {expected:?}"))
        .collect();
    assert_eq!(wrong, Vec::<String>::new());
}

const LANES: &str = "scope main;

const by_lanes := fn(values: u32x4, counts: u8x4) -> u32x4 {
    return values << counts;
};

const by_wider_lanes := fn(values: u8x4, counts: u64x4) -> u8x4 {
    return values >> counts;
};

const by_one := fn(values: u16x3, count: u128) -> u16x3 {
    return values << count;
};
";

/// Each lane is shifted by its own count, whose lanes have a width of their own, or all by one, R-045.
#[test]
fn the_interpreter_shifts_lane_by_lane() {
    let lanes = |type_name: &str, bits: u32, numbers: &[u128]| {
        let bytes = numbers.iter().flat_map(|&number| value(type_name, bits, number).bytes).collect();
        Value { type_name: type_name.to_owned(), bytes }
    };
    let call = |function: &str, arguments: Vec<Value>| Call { function: function.to_owned(), arguments };
    let words = lanes("u32x4", 32, &[1, 3, 0x8000_0001, 5]);
    let bytes = lanes("u8x4", 8, &[255, 128, 7, 1]);
    // The fourth lane of three is zero, R-045.
    let threes = lanes("u16x3", 16, &[1, 0x8001, 0xffff, 0]);
    let calls = [
        call("by_lanes", vec![words.clone(), lanes("u8x4", 8, &[31, 0, 1, 4])]),
        call("by_lanes", vec![words, lanes("u8x4", 8, &[1, 32, 1, 1])]),
        call("by_wider_lanes", vec![bytes.clone(), lanes("u64x4", 64, &[1, 7, 0, 3])]),
        call("by_wider_lanes", vec![bytes, lanes("u64x4", 64, &[1, 7, 0, 256])]),
        call("by_one", vec![threes.clone(), value("u128", 128, 15)]),
        call("by_one", vec![threes, value("u128", 128, 1 << 64)]),
    ];
    let trapped = || Outcome::Trapped("shift".to_owned());
    let expected = [
        Outcome::Returned(lanes("u32x4", 32, &[0x8000_0000, 3, 2, 80])),
        trapped(),
        Outcome::Returned(lanes("u8x4", 8, &[127, 1, 7, 0])),
        trapped(),
        Outcome::Returned(lanes("u16x3", 16, &[0x8000, 0x8000, 0x8000, 0])),
        trapped(),
    ];
    assert_eq!(interpreted("lanes", LANES, &calls), expected);
}
