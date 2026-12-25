//! `crates/fuzz/src/generate_body.rs`: the interpreter gives what the model of every generated program does, one seed
//! gives one program, and the programs reach every row the interpreter compiles.

use std::collections::BTreeSet;

use backend::ir::module_verify;
use backend::lower::{function_hash, module_lower};
use frontend::interpret::Opcode;
use fuzz::generate_body::{Ending, program_check, program_random};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

#[test]
fn the_interpreter_agrees_with_the_model() {
    let test = SeededTest::new("fuzz", "generate_body::the_interpreter_agrees_with_the_model", 20_000);
    seeded_run(&test, |seed| program_check(&mut Random::from_seed(seed)));
}

/// Lowering reads its input alone: the module verifies, a second one is the same, and each function's hash is what
/// `function_hash`, which lowers it apart from the others, gives.
#[test]
fn a_program_lowers_to_ir_that_verifies_and_to_the_hash_of_its_twin() {
    let test = SeededTest::new(
        "fuzz",
        "generate_body::a_program_lowers_to_ir_that_verifies_and_to_the_hash_of_its_twin",
        20_000,
    );
    seeded_run(&test, |seed| {
        let inputs = program_random(&mut Random::from_seed(seed)).inputs();
        let module = module_lower("generated", &inputs, None);
        module_verify(&module).map_err(|error| format!("the lowering made invalid IR: {error}"))?;
        if module_lower("generated", &inputs, None) != module {
            return Err("one program lowered to two modules".to_owned());
        }
        for (input, function) in inputs.iter().zip(&module.functions) {
            if function_hash(input).hash != function.hash(&module.symbols).0 {
                return Err(format!("{} has another hash in its module", input.symbol));
            }
        }
        Ok(())
    });
}

#[test]
fn programs_repeat_from_their_seed_and_end_in_every_way() {
    let (mut returned, mut traps, mut exceeded) = (0, BTreeSet::new(), 0);
    let mut opcodes: BTreeSet<String> = BTreeSet::new();
    for seed in 0..400 {
        let run = || {
            let mut random = Random::from_seed(Seed(seed));
            let program = program_random(&mut random);
            let last = program.declarations.len() - 1;
            let arguments = program.arguments_random(&mut random, last);
            let ending = program.model(last, &arguments, 8);
            let written = program.compiled();
            let mut lines = String::new();
            for &declaration in &program.declarations {
                written.bytecode(declaration).expect("it is written").describe_into(&mut lines);
            }
            (ending, lines)
        };
        let (ending, lines) = run();
        assert_eq!((&ending, &lines), (&run().0, &run().1), "seed {seed}");
        match ending.0 {
            Ending::Returned(_) => returned += 1,
            Ending::Trapped(kind) => {
                traps.insert(kind.name());
            }
            Ending::Exceeded => exceeded += 1,
        }
        opcodes.extend(lines.lines().filter_map(|line| line.split(' ').nth(1)).map(str::to_owned));
    }
    assert!(returned > 100 && exceeded > 0, "{returned} returned, {exceeded} exceeded");
    assert_eq!(traps, BTreeSet::from(["division", "limit", "overflow"]));
    // What the generator leaves to the tests of `tests/frontend/interpret/`.
    for left in [
        Opcode::Text,
        Opcode::Function,
        Opcode::LoadPointer,
        Opcode::StorePointer,
        Opcode::Scale,
        Opcode::Step,
        Opcode::CallValue,
        Opcode::TailCall,
        Opcode::Present,
        Opcode::Lanes,
        Opcode::LaneIndex,
        Opcode::BitNot,
        Opcode::Negate,
        Opcode::MultiplyAdd,
        Opcode::ConvertRound,
        Opcode::ConvertTruncate,
        Opcode::ConvertSaturate,
    ] {
        assert!(!opcodes.contains(&format!("{left:?}")), "{left:?} is generated now");
    }
    assert_eq!(opcodes.len(), 35, "{opcodes:?}");
}
