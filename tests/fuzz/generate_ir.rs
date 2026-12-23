//! `crates/fuzz/src/generate_ir.rs`: hello's IR and every generated module verify, a module has the functions asked
//! for, and one seed gives one module.

use std::collections::BTreeSet;

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;
use fuzz::generate_ir::{hello_module, module_random, module_random_blocks};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

const FUNCTION_COUNT_MAX: u64 = 8;

#[test]
fn hello_module_verifies_with_its_entry() {
    let module = hello_module();
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module.entry, Some(0));
}

#[test]
fn generated_modules_verify_and_repeat_from_their_seed() {
    let test = SeededTest {
        target: "fuzz",
        name: "generate_ir::generated_modules_verify_and_repeat_from_their_seed",
        seeds_full: 500,
    };
    seeded_run(&test, |seed| {
        let function_count = seed.0 % FUNCTION_COUNT_MAX + 1;
        let module = module_random(&mut Random::from_seed(seed), "generated", function_count);
        module_verify(&module).map_err(|error| format!("the generator made invalid IR: {error}"))?;
        if module.functions.len() as u64 != function_count {
            return Err(format!("{} functions, not {function_count}", module.functions.len()));
        }
        if module_random(&mut Random::from_seed(seed), "generated", function_count) != module {
            return Err("one seed gave two modules".to_owned());
        }
        Ok(())
    });
}

#[test]
fn distinct_seeds_give_distinct_modules() {
    let first = module_random(&mut Random::from_seed(Seed(1)), "generated", 4);
    let second = module_random(&mut Random::from_seed(Seed(2)), "generated", 4);
    assert_ne!(first, second);
}

#[test]
fn generated_blocks_verify_and_repeat_from_their_seed() {
    let test = SeededTest {
        target: "fuzz",
        name: "generate_ir::generated_blocks_verify_and_repeat_from_their_seed",
        seeds_full: 500,
    };
    seeded_run(&test, |seed| {
        let function_count = seed.0 % FUNCTION_COUNT_MAX + 1;
        let module = module_random_blocks(&mut Random::from_seed(seed), "generated", function_count);
        module_verify(&module).map_err(|error| format!("the generator made invalid IR: {error}"))?;
        if module_random_blocks(&mut Random::from_seed(seed), "generated", function_count) != module {
            return Err("one seed gave two modules".to_owned());
        }
        Ok(())
    });
}

/// Every landed row of the opcode table comes out of the generator, so the property tests and the fuzz target over it reach
/// each one's code.
#[test]
fn generated_blocks_reach_every_opcode() {
    let mut reached = BTreeSet::new();
    for seed in 0..64 {
        let module = module_random_blocks(&mut Random::from_seed(Seed(seed)), "generated", FUNCTION_COUNT_MAX);
        for function in &module.functions {
            reached.extend(function.instructions.iter().map(|instruction| instruction.opcode.name()));
        }
    }
    let missing: Vec<&str> =
        Opcode::landed().map(|opcode| opcode.name()).filter(|name| !reached.contains(name)).collect();
    assert!(missing.is_empty(), "the generator never writes {missing:?}");
}

/// A function with blocks returns aggregates, loads them whole and lays out a part of `void`, so codegen's copies meet
/// each.
#[test]
fn generated_blocks_return_and_load_aggregates_with_void_parts() {
    let (mut returned, mut loaded, mut void_parts) = (0, 0, 0);
    for seed in 0..64 {
        let module = module_random_blocks(&mut Random::from_seed(Seed(seed)), "generated", FUNCTION_COUNT_MAX);
        for function in &module.functions {
            returned += usize::from(function.result.as_layout().is_some());
            loaded += function
                .instructions
                .iter()
                .filter(|item| item.opcode == Opcode::Load && item.type_word.as_layout().is_some())
                .count();
            void_parts += function
                .layouts
                .iter()
                .flat_map(|layout| (0..layout.field_count).filter_map(|index| function.field(layout, index)))
                .filter(|field| field.field_type.is_void())
                .count();
        }
    }
    assert!(returned > 0 && loaded > 0 && void_parts > 0, "{returned} returned, {loaded} loaded, {void_parts} void");
}
