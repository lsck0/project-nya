//! `crates/backend/src/codegen_spirv/number.rs`: generated arithmetic on a device against its CPU run, R-091, R-095.

use backend::codegen_spirv::{Form, shader_generate};
use harness::sim::{Platform, Random, SeededTest, seeded_run};

use fuzz::generate_shader::{DEPTH_DRIVEN, Words, shader_main, shader_random};

use super::body::{bytes_write, compute_run, runner, words_bytes, written};

/// The exit status of a trapped program, R-121.
const TRAP_STATUS: i32 = 101;
/// Each compared shader is one process on the CPU and one device.
const COMPARED_SHADERS: SeededTest = SeededTest {
    target: "backend",
    name: "codegen_spirv::number::generated_shaders_give_the_cpus_results_on_a_device",
    seeds_full: 24,
};

/// A generated compute shader writes on the device what its IR writes through LLVM, and reports a trap where that run
/// ends in one, R-091, R-095.
#[test]
fn generated_shaders_give_the_cpus_results_on_a_device() {
    let platform = Platform::real();
    let program = runner(&platform, "run_compute");
    let (mut trapped, mut ran_whole) = (0, 0);
    seeded_run(&COMPARED_SHADERS, |seed| {
        let mut random = Random::from_seed(seed);
        let shader = shader_random(&mut random, "compared", seed.0 % 2 == 1, DEPTH_DRIVEN);
        let input: Words = std::array::from_fn(|_| random.next_u64() as u32);
        let on_cpu = crate::module_run(shader_main(&shader, &input));
        let code = shader_generate(&shader, Form::Combined).map_err(|error| error.to_string())?;
        let read = bytes_write(&platform, "compared.words", &words_bytes(&input));
        let resources = [vec!["read".to_owned(), read], written(4 * input.len())];
        let bytes = compute_run(&platform, &program, ("compared", &shader.name), &code, &resources)?;
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect();
        let (written, report) = words.split_at(input.len());
        // A signal ends the run at a trap, or the trap handler with its status once it is linked in, R-121.
        if matches!(on_cpu.code, None | Some(TRAP_STATUS)) {
            trapped += 1;
            assert!(!report.is_empty() && report[0] > 0, "the CPU trapped and the device reported nothing");
            assert!((report[2] as usize) < code.sites.len(), "the report names site {}", report[2]);
            return Ok(());
        }
        ran_whole += 1;
        assert_eq!(on_cpu.code, Some(0), "{}", String::from_utf8_lossy(&on_cpu.stderr));
        assert!(report.is_empty() || report[0] == 0, "the device alone reported trap {report:?}");
        assert_eq!(on_cpu.stdout, words_bytes(written), "the CPU and the device differ");
        Ok(())
    });
    let is_replay = trapped + ran_whole < COMPARED_SHADERS.seeds_full;
    assert!(is_replay || (trapped > 0 && ran_whole > 0), "{trapped} shaders trapped and {ran_whole} did not");
}
