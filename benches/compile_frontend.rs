//! The `divan` benches of every row's input, reporting time and lines per second, or items per second for an
//! infrastructure row, each timing only the part its input's preparation leaves. `-wall` instead times each input's
//! fastest of a few runs and prints `wall <input> <ns>` per input, which `cargo xtask bench` reports beside the
//! instruction counts.

mod inputs;

use divan::Bencher;
use divan::counter::ItemsCount;
use harness::NotSupported;
use harness::sim::{Clock, Console, Environment, RealClock, RealConsole, RealEnvironment};

const WALL_FLAG: &str = "-wall";
const WALL_RUNS: usize = 3;

#[divan::bench(args = inputs::INPUTS.iter().map(|input| input.name))]
fn input(bencher: Bencher, name: &str) {
    let Some(input) = inputs::INPUTS.iter().find(|input| input.name == name) else {
        panic!("{name} is no input of benches/inputs.rs");
    };
    bencher
        .counter(ItemsCount::new(input.items))
        .with_inputs(|| inputs::measured(input))
        .bench_values(|measured| measured());
}

/// Each input's fastest run of `WALL_RUNS`, after one to warm up; `open <row> <phase>` for one whose first run reaches
/// `harness::not_supported`.
fn wall_print() {
    let clock = RealClock::new();
    let mut text = String::new();
    for input in inputs::INPUTS {
        if let Err(payload) = std::panic::catch_unwind(input.run) {
            match payload.downcast_ref::<NotSupported>() {
                Some(NotSupported(phase)) => text.push_str(&format!("open {} {phase}\n", input.name)),
                None => std::panic::resume_unwind(payload),
            }
            continue;
        }
        let fastest = (0..WALL_RUNS)
            .map(|_| {
                let measured = inputs::measured(input);
                let start = clock.now_ns();
                let kept = measured();
                let elapsed = clock.now_ns() - start;
                drop(kept);
                elapsed
            })
            .min()
            .unwrap_or_default();
        text.push_str(&format!("wall {} {fastest}\n", input.name));
    }
    RealConsole::new().output_write(text.as_bytes());
}

fn main() {
    let arguments = RealEnvironment::new().arguments().unwrap_or_default();
    if arguments.iter().any(|argument| argument == WALL_FLAG) {
        wall_print();
    } else {
        divan::main();
    }
}
