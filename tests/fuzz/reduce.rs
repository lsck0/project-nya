//! The reducer: the sequence pass against planted predicates, the tree pass over a line-deleting proposer, and the
//! regression writer over the simulated file system.

use std::path::Path;

use fuzz::reduce::{
    Edits, REGRESSIONS_DIRECTORY, ReduceError, ReduceOptions, Reduction, RegressionPaths, case_reduce, choices_shrink,
    regression_write, tree_shrink,
};
use harness::sim::{Faults, FileSystem, Random, Seed, SimulatedFileSystem};

/// The program a sequence replays to: each choice as four little-endian bytes.
fn bytes_replay(choices: &[u32]) -> Option<Vec<u8>> {
    Some(choices.iter().flat_map(|choice| choice.to_le_bytes()).collect())
}

fn choices_read(program: &[u8]) -> Vec<u32> {
    program.as_chunks::<4>().0.iter().map(|&chunk| u32::from_le_bytes(chunk)).collect()
}

/// The planted failure: a 7, and a 9 somewhere after it.
fn seven_then_nine(program: &[u8]) -> bool {
    let choices = choices_read(program);
    choices.iter().position(|&choice| choice == 7).is_some_and(|seven| choices[seven + 1..].contains(&9))
}

/// A sequence of `length` draws below 1000 from `seed`, a 7 and a later 9 planted in it.
fn planted_sequence(seed: Seed, length: u64) -> Vec<u32> {
    let mut random = Random::from_seed(seed);
    let mut choices: Vec<u32> = (0..length).map(|_| random.below(1000) as u32).collect();
    let seven = random.below(length - 1) as usize;
    let nine = seven + 1 + random.below(length - 1 - seven as u64) as usize;
    choices[seven] = 7;
    choices[nine] = 9;
    choices
}

fn shrunk(choices: &[u32]) -> Reduction {
    choices_shrink(choices, bytes_replay, seven_then_nine, &ReduceOptions::STANDARD).expect("the sequence fails")
}

#[test]
fn choices_shrink_planted_seven_then_nine_to_its_minimum() {
    let reduction = shrunk(&[3, 7, 12, 40, 9, 9, 1]);
    assert_eq!(reduction.choices, [7, 9]);
    assert_eq!(reduction.program, bytes_replay(&[7, 9]).expect("replays"));
    assert!(!reduction.exhausted);
}

#[test]
fn choices_shrink_planted_sequences_to_minimum_over_seeds() {
    for seed in 0..200 {
        let choices = planted_sequence(Seed(seed), 2 + seed % 300);
        let reduction = shrunk(&choices);
        assert_eq!(reduction.choices, [7, 9], "seed {seed}");
        assert!(!reduction.exhausted, "seed {seed}");
    }
}

#[test]
fn choices_shrink_is_idempotent() {
    for seed in 0..50 {
        let first = shrunk(&planted_sequence(Seed(seed), 64));
        let second = shrunk(&first.choices);
        assert_eq!(second.choices, first.choices, "seed {seed}");
        assert_eq!(second.program, first.program, "seed {seed}");
    }
}

#[test]
fn choices_shrink_gives_one_result_per_input_over_seeds() {
    for seed in 0..100 {
        let choices = planted_sequence(Seed(seed), 128);
        assert_eq!(shrunk(&choices), shrunk(&choices), "seed {seed}");
    }
}

#[test]
fn choices_shrink_lowers_value_to_least_failing() {
    let at_least_100 = |program: &[u8]| choices_read(program).iter().any(|&choice| choice >= 100);
    let reduction = choices_shrink(&[5, 2500, 3, 40_000], bytes_replay, at_least_100, &ReduceOptions::STANDARD)
        .expect("the sequence fails");
    assert_eq!(reduction.choices, [100]);
}

#[test]
fn choices_shrink_keeps_only_sequences_replay_accepts() {
    let even_length = |choices: &[u32]| if choices.len().is_multiple_of(2) { bytes_replay(choices) } else { None };
    let reduction = choices_shrink(&[1, 2, 7, 9, 3, 4], even_length, seven_then_nine, &ReduceOptions::STANDARD)
        .expect("the sequence fails");
    assert_eq!(reduction.choices, [7, 9]);
    let four_choices = |program: &[u8]| choices_read(program).len() == 4;
    let reduction =
        choices_shrink(&[0, 7, 8, 9], even_length, four_choices, &ReduceOptions::STANDARD).expect("the sequence fails");
    assert_eq!(reduction.choices, [0, 0, 0, 0]);
}

#[test]
fn choices_shrink_stops_at_budget_with_smallest_failing_so_far() {
    let choices = planted_sequence(Seed(3), 256);
    let options = ReduceOptions { replays_max: 20 };
    let reduction = choices_shrink(&choices, bytes_replay, seven_then_nine, &options).expect("the sequence fails");
    assert!(reduction.exhausted);
    assert_eq!(reduction.replays, 20);
    assert!(reduction.choices.len() < choices.len());
    assert!(seven_then_nine(&reduction.program));
    assert_eq!(bytes_replay(&reduction.choices), Some(reduction.program));
}

#[test]
fn choices_shrink_refuses_case_that_does_not_fail() {
    let error = choices_shrink(&[9, 7], bytes_replay, seven_then_nine, &ReduceOptions::STANDARD);
    assert_eq!(error, Err(ReduceError::NotFailing));
    let error = choices_shrink(&[7, 9], |_: &[u32]| None, seven_then_nine, &ReduceOptions::STANDARD);
    assert_eq!(error, Err(ReduceError::ReplayRejected));
}

/// A stand-in for the parser's proposer: deletes each line, the longest first, then lowers each digit to `0`.
fn lines_propose(program: &[u8], edits: &mut Edits) {
    let mut lines: Vec<(u32, u32)> = Vec::new();
    let mut start = 0;
    for (index, &byte) in program.iter().enumerate() {
        if byte == b'\n' {
            lines.push((start, index as u32 + 1));
            start = index as u32 + 1;
        }
    }
    if (start as usize) < program.len() {
        lines.push((start, program.len() as u32));
    }
    lines.sort_by_key(|&(start, end)| (std::cmp::Reverse(end - start), start));
    for (start, end) in lines {
        edits.push(start, end, b"");
    }
    for (index, &byte) in program.iter().enumerate() {
        if byte.is_ascii_digit() && byte != b'0' {
            edits.push(index as u32, index as u32 + 1, b"0");
        }
    }
}

const TREE_PROGRAM: &[u8] = b"scope main;\nconst a := 1;\nconst b := boom(42);\nconst c := 3;\n";

fn has_boom(program: &[u8]) -> bool {
    program.windows(4).any(|window| window == b"boom")
}

#[test]
fn tree_shrink_deletes_lines_and_lowers_digits_to_fixpoint() {
    let reduction = tree_shrink(TREE_PROGRAM, lines_propose, has_boom, &ReduceOptions::STANDARD).expect("fails");
    assert_eq!(reduction.program, b"const b := boom(00);\n");
    assert!(!reduction.exhausted);
    let again = tree_shrink(&reduction.program, lines_propose, has_boom, &ReduceOptions::STANDARD).expect("fails");
    assert_eq!(again.program, reduction.program);
    assert_eq!(again.replays, 1, "only the deletion of the one line is left to try");
}

#[test]
fn tree_shrink_skips_edits_that_do_not_shrink() {
    let grow = |_: &[u8], edits: &mut Edits| edits.push(0, 0, b"boom");
    let reduction = tree_shrink(b"boom", grow, has_boom, &ReduceOptions::STANDARD).expect("fails");
    assert_eq!(reduction.program, b"boom");
    assert_eq!(reduction.replays, 0);
    assert_eq!(tree_shrink(b"calm", grow, has_boom, &ReduceOptions::STANDARD), Err(ReduceError::NotFailing));
}

#[test]
fn case_reduce_runs_sequence_pass_then_tree_pass() {
    let text_replay = |choices: &[u32]| {
        let mut program = String::from("scope main;\n");
        for choice in choices {
            program += &if choice % 3 == 0 { String::from("boom();\n") } else { format!("calm({choice});\n") };
        }
        Some(program.into_bytes())
    };
    let reduction =
        case_reduce(&[4, 10, 6, 8], text_replay, has_boom, lines_propose, &ReduceOptions::STANDARD).expect("fails");
    assert_eq!(reduction.choices, [0]);
    assert_eq!(text_replay(&reduction.choices), Some(b"scope main;\nboom();\n".to_vec()));
    assert_eq!(reduction.program, b"boom();\n");
}

#[test]
fn case_reduce_skips_tree_pass_when_sequence_pass_spends_budget() {
    let choices = planted_sequence(Seed(3), 256);
    let options = ReduceOptions { replays_max: 20 };
    let mut proposals = 0;
    let propose = |program: &[u8], edits: &mut Edits| {
        proposals += 1;
        lines_propose(program, edits);
    };
    let reduction = case_reduce(&choices, bytes_replay, seven_then_nine, propose, &options).expect("fails");
    assert!(reduction.exhausted);
    assert_eq!(reduction.replays, 20);
    assert_eq!(proposals, 0);
    assert_eq!(bytes_replay(&reduction.choices), Some(reduction.program));
}

#[test]
fn regression_write_writes_program_and_expected_through_simulated_file_system() {
    let files = SimulatedFileSystem::new(Seed(1), Faults::NONE);
    let directory = Path::new("/project").join(REGRESSIONS_DIRECTORY);
    let reduction = shrunk(&[1, 7, 2, 9]);
    let paths = regression_write(&files, &directory, Seed(4242), &reduction.program, b"trap: overflow\n")
        .expect("the simulated write succeeds");
    assert_eq!(paths, RegressionPaths::new(&directory, Seed(4242)));
    assert_eq!(paths.program, Path::new("/project/tests/regressions/4242.nl"));
    assert_eq!(paths.expected, Path::new("/project/tests/regressions/4242.expected"));
    assert_eq!(files.read(&paths.program).expect("written"), reduction.program);
    assert_eq!(files.read(&paths.expected).expect("written"), b"trap: overflow\n");
    assert_eq!(files.read_dir(&directory).expect("listed"), [paths.expected.clone(), paths.program.clone()]);
}

#[test]
fn regression_write_reports_failed_write() {
    let files = SimulatedFileSystem::new(Seed(2), Faults::NONE);
    files.write(Path::new("/project/tests"), b"a file, not a directory").expect("written");
    let error = regression_write(&files, Path::new("/project/tests/regressions"), Seed(5), b"scope main;\n", b"")
        .expect_err("a file stands where the directory goes");
    assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);
}

#[test]
fn regression_write_failing_program_write_leaves_no_program() {
    let files = SimulatedFileSystem::new(Seed(3), Faults::NONE);
    let directory = Path::new("/project/tests/regressions");
    let paths = RegressionPaths::new(directory, Seed(6));
    files.write(&paths.program.join("stale"), b"a file, so the program's path is a directory").expect("written");
    let error = regression_write(&files, directory, Seed(6), b"scope main;\n", b"trap\n")
        .expect_err("the program's path is taken");
    assert_eq!(error.kind(), std::io::ErrorKind::IsADirectory);
    assert_eq!(files.read(&paths.program).expect_err("no program written").kind(), std::io::ErrorKind::IsADirectory);
    assert_eq!(files.read(&paths.expected).expect("written first"), b"trap\n");
}

#[test]
fn choices_shrink_lowers_each_kept_choice_to_least_failing_over_seeds() {
    for seed in 0..100 {
        let mut random = Random::from_seed(Seed(seed));
        let wanted = 1 + random.below(4) as usize;
        let mut choices: Vec<u32> = (0..2 + random.below(200)).map(|_| random.below(1000) as u32).collect();
        for _ in 0..wanted {
            let position = random.below(choices.len() as u64) as usize;
            choices.insert(position, 101 + random.below(10_000) as u32);
        }
        let large_enough =
            |program: &[u8]| choices_read(program).iter().filter(|&&choice| choice > 100).count() >= wanted;
        let reduction =
            choices_shrink(&choices, bytes_replay, large_enough, &ReduceOptions::STANDARD).expect("the sequence fails");
        assert_eq!(reduction.choices, vec![101; wanted], "seed {seed}");
        assert_eq!(bytes_replay(&reduction.choices), Some(reduction.program), "seed {seed}");
    }
}
