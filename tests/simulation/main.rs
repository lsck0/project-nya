//! Seeded whole-compiler scenarios: each stage's schedule test, its output one under seeded schedules and faults.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::syntax::{Tokens, lex};
use harness::jobs::{SimulatedExecutor, map};
use harness::log::Level;
use harness::sim::{Faults, FileSystem, Platform, Random, Seed, SeededTest, seeded_run};
use harness::trace::{SessionOptions, session_begin};

const FILE_COUNT: u64 = 16;
const FILE_LENGTH_MAX: u64 = 512;
const CORPUS_SEED: Seed = Seed(0x006c_6578);
const WORDS: &[&str] =
    &["scope", "const", "x", ":=", "1.5e-3", "\"text\\n\"", ";", "\n", " ", "// note", "fn", "(", ")"];

/// Seeded files under `/project`, the same for every platform they are written to.
fn corpus_write(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    let mut random = Random::from_seed(CORPUS_SEED);
    (0..FILE_COUNT)
        .map(|index| {
            let path = PathBuf::from(format!("/project/file_{index}.nl"));
            let length = random.below(FILE_LENGTH_MAX + 1);
            let mut bytes = Vec::new();
            while (bytes.len() as u64) < length {
                bytes.extend_from_slice(WORDS[random.below(WORDS.len() as u64) as usize].as_bytes());
            }
            platform.files.write(&path, &bytes).expect("the simulated file system writes");
            (path, bytes)
        })
        .collect()
}

/// The lexer over every file, read through the platform's `FileSystem`, one job per file on a `SimulatedExecutor`,
/// inside a trace session, so each read is a fault point.
fn lex_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> Vec<Result<(Vec<u8>, Tokens), String>> {
    let files: Arc<dyn FileSystem> = platform.files.clone();
    let work = Arc::new(move |path: PathBuf| {
        let bytes = files.read(Path::new(&path)).map_err(|error| error.to_string())?;
        let tokens = lex(&bytes);
        Ok((bytes, tokens))
    });
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let outputs = map(&SimulatedExecutor::new(schedule), paths, work)
        .into_iter()
        .map(|result| result.map_err(|crash| crash.message).and_then(|output| output))
        .collect();
    session.end();
    outputs
}

#[test]
fn lex_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let reference: Vec<Tokens> = corpus.iter().map(|(_, bytes)| lex(bytes)).collect();
    let test = SeededTest { target: "simulation", name: "lex_schedules", seeds_full: 100, seeds_nightly: 10_000 };
    seeded_run(&test, |seed| {
        let outputs = lex_run(&reference_platform, seed, paths.clone());
        for (index, output) in outputs.iter().enumerate() {
            match output {
                Ok((_, tokens)) if *tokens == reference[index] => {}
                _ => return Err(format!("file {index} lexes differently under schedule {seed:?}")),
            }
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        corpus_write(&faulted);
        for (index, output) in lex_run(&faulted, seed, paths.clone()).into_iter().enumerate() {
            let Ok((bytes, tokens)) = output else { continue };
            if !corpus[index].1.starts_with(&bytes) {
                return Err(format!("file {index} reads bytes that are not a prefix of its own under {seed:?}"));
            }
            let expected = if bytes.len() == corpus[index].1.len() { &reference[index] } else { &lex(&bytes) };
            if tokens != *expected {
                return Err(format!("file {index} lexes differently after a faulted read under {seed:?}"));
            }
        }
        Ok(())
    });
}
