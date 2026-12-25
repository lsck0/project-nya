//! The lowering of a checked program on several threads, R-015: which form of a later phase ends it, how many functions
//! it lowers and which frames it finds too large are the program's own, whatever the count of threads.

use std::path::Path;

use frontend::diagnostic::Code;
use harness::jobs::ThreadExecutor;
use harness::sim::Seed;

use crate::check::platform_with_std;
use crate::outline::program_load;

const THREADS: [usize; 4] = [1, 2, 8, 32];
/// More functions than one worker claims at once, so that several workers lower at every count of threads past one.
const FUNCTIONS: usize = 200;

/// What a lowering says: the functions it lowered and those whose frame is too large, by name and in order, or the
/// phase of the form that ended it.
type Said = Result<(u64, Vec<String>), &'static str>;

fn lowering_of(source: &str, threads: usize) -> Said {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(crate::SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    loaded.database.code_hasher_install(backend::lower::function_hash);
    for &file in loaded.database.files() {
        let (diagnostics, _) = loaded.file_check(file);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
    let executor = ThreadExecutor::new(threads);
    let lowered = harness::crash::not_supported_catch(|| loaded.database.functions_lower(&executor));
    let lowered = lowered.map_err(|form| form.0)?;
    let mut framed = Vec::new();
    for &file in loaded.database.files() {
        for diagnostic in loaded.database.file_code_diagnostics(file, &lowered) {
            assert_eq!(diagnostic.code, Code::FrameTooLarge);
            framed.push(diagnostic.message.clone());
        }
    }
    assert_eq!(lowered.has_frames_too_large(), !framed.is_empty());
    Ok((lowered.count, framed))
}

/// `FUNCTIONS` functions, the one at each index of `placed` with the function beside it.
fn program(placed: &[(usize, &str)]) -> String {
    let mut text = "scope main;\n\nconst meta := scope \"std/meta\";\n\n".to_owned();
    for index in 0..FUNCTIONS {
        let function = placed.iter().find(|&&(place, _)| place == index).map_or(PLAIN, |&(_, function)| function);
        text.push_str(&format!("const step_{index} := {function};\n"));
    }
    text.push_str("const main := fn() {};\n");
    text
}

const PLAIN: &str = "fn(value: u64) {\n    let mut held := value;\n}";
const FRAME_TOO_LARGE: &str = "fn(value: u64[300000000]) {\n    let mut held := value;\n}";
const WAITS_FOR_P7: &str = "fn() {\n    meta.trap(.assert, \"no\");\n}";

#[test]
fn a_lowering_says_the_same_at_every_count_of_threads() {
    let programs = [
        program(&[]),
        program(&[(150, FRAME_TOO_LARGE), (7, FRAME_TOO_LARGE), (90, FRAME_TOO_LARGE)]),
        program(&[(3, FRAME_TOO_LARGE), (180, WAITS_FOR_P7)]),
    ];
    let expected = programs.each_ref().map(|source| lowering_of(source, 1));
    let (_, framed) = expected[1].as_ref().expect("the frames alone end no lowering");
    let names: Vec<&str> = framed.iter().filter_map(|message| message.split('`').nth(1)).collect();
    assert_eq!(names, ["step_7", "step_90", "step_150"]);
    assert_eq!(expected[2], Err("P7"));
    for (source, expected) in programs.iter().zip(&expected) {
        for threads in THREADS {
            assert_eq!(&lowering_of(source, threads), expected, "{threads} threads");
        }
    }
}
