//! `crates/fuzz/src/generate_shader.rs`: the generated shaders hold every kind of region, their CPU run verifies, and one
//! seed gives one shader.

use std::collections::BTreeSet;

use backend::ir::module_verify;
use fuzz::generate_shader::{DEPTH_MAX, Words, shader_main, shader_random};
use harness::sim::{Random, Seed};

const SHADERS: u64 = 64;

#[test]
fn generated_shaders_hold_every_region_and_repeat_from_their_seed() {
    let mut kinds: BTreeSet<String> = BTreeSet::new();
    for seed in 0..SHADERS {
        let generated = |traps| shader_random(&mut Random::from_seed(Seed(seed)), "generated", traps, DEPTH_MAX);
        for traps in [false, true] {
            let shader = generated(traps);
            assert_eq!(module_verify(&shader_main(&shader, &Words::default())), Ok(()), "seed {seed}");
            let again = generated(traps);
            assert_eq!(shader.module.functions, again.module.functions, "seed {seed} gives one shader");
            assert_eq!(shader.regions, again.regions, "seed {seed} gives one table of regions");
            kinds.extend(shader.regions.iter().flatten().map(|region| format!("{:?}", region.kind)));
        }
    }
    let expected = ["Block", "If", "Loop", "Switch"].map(str::to_owned);
    assert_eq!(kinds, BTreeSet::from(expected));
}
