//! `crates/fuzz/src/generate_ir.rs`: hello's IR and every generated module verify, a module has the functions asked
//! for, and one seed gives one module.

use backend::ir::module_verify;
use fuzz::generate_ir::{hello_module, module_random};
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
        seeds_nightly: 50_000,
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
