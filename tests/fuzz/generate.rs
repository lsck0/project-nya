//! The program generator: every program it draws parses without a diagnostic and formats to a fixed point, replays
//! from its choices, and shrinks through the reducer to the smallest program that keeps a planted failure.

use frontend::diagnostic::FileId;
use frontend::format::format;
use frontend::syntax::parse;
use fuzz::generate::{program_generate, program_replay};
use fuzz::reduce::{ReduceOptions, choices_shrink};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

#[test]
fn generated_programs_parse_clean_and_format_to_a_fixed_point() {
    let test = SeededTest {
        target: "fuzz",
        name: "generated_programs_parse_clean_and_format_to_a_fixed_point",
        seeds_full: 1_000,
    };
    seeded_run(&test, |seed: Seed| {
        let program = program_generate(&mut Random::from_seed(seed));
        let shown = || String::from_utf8_lossy(&program.text).into_owned();
        let tree = parse(&program.text, FileId(0), "main");
        if !tree.diagnostics.is_empty() {
            return Err(format!("{:?} in\n{}", tree.diagnostics, shown()));
        }
        let output =
            format(&program.text, FileId(0), "main").map_err(|refusal| format!("{refusal} in\n{}", shown()))?;
        if format(&output, FileId(0), "main").as_ref() != Ok(&output) {
            return Err(format!("formatting twice differs for\n{}", shown()));
        }
        if program_replay(&program.choices) != program.text {
            return Err(format!("the choices replay to another program than\n{}", shown()));
        }
        Ok(())
    });
}

#[test]
fn every_prefix_of_a_sequence_replays_to_a_program() {
    let program = program_generate(&mut Random::from_seed(Seed(7)));
    for end in 0..=program.choices.len() {
        let text = program_replay(&program.choices[..end]);
        assert!(parse(&text, FileId(0), "main").diagnostics.is_empty(), "the prefix of {end} choices parses clean");
    }
}

#[test]
fn the_reducer_shrinks_a_generated_program_to_the_smallest_with_a_loop() {
    let has_loop = |program: &[u8]| program.windows(4).any(|window| window == b"for ");
    let seed = (0..1_000).map(Seed).find(|&seed| has_loop(&program_generate(&mut Random::from_seed(seed)).text));
    let seed = seed.expect("a seed below 1000 generates a `for` loop");
    let program = program_generate(&mut Random::from_seed(seed));
    let replay = |choices: &[u32]| Some(program_replay(choices));
    let reduction = choices_shrink(&program.choices, replay, has_loop, &ReduceOptions::STANDARD)
        .expect("the generated program has its loop");
    let text = String::from_utf8_lossy(&reduction.program).into_owned();
    assert!(has_loop(&reduction.program), "{text}");
    assert!(reduction.program.len() < program.text.len(), "{text} is smaller");
    assert_eq!(text, "scope main;\nconst f := fn() {\nfor a in a {\n}\n};\n");
}
