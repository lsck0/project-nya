//! The program a fuzz target keeps from one input to the next. An input's own file is exchanged in it as an editor's is
//! in the language server's, so an input costs what it brings and not the parsing of the `std/` it imports.
//!
//! 1. `target_start`, from the wrapper's `init`, loads every file of `std/` once, and `std_run` runs the target over a
//!    program of them, so that what the first use of `std/` costs falls outside the time of any input.
//! 2. `kept_run` takes a program of the target, `Program::input_set` brings it to the input, and the target's work runs
//!    over it, its panic held back.
//! 3. After a panic the work runs again over a program loaded for this input alone. A panic there is the input's
//!    finding, told as it always was. Without one the input fails only after those before it, a fault of the
//!    incremental database, told as that.
//!
//! Under `FUZZ_INPUTS_VARIABLE` each input is written to a file before it runs, so the inputs that led to a finding are
//! there however the process ended, by an abort and by a hang too.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Once;

use frontend::database::SourceText;
use frontend::loader::{Layout, Library, Loaded};
use harness::jobs::SimulatedExecutor;
use harness::sim::{
    Environment, FUZZ_INPUTS_VARIABLE, Faults, FileSystem, Platform, RealEnvironment, RealFileSystem, Seed,
};

use crate::checkout::{SHADER_COMPILER, std_sources, std_write};
use crate::targets::{
    CHECK_LIBRARY_PATH, CHECK_PARTS, CHECK_PATH, CHECK_STD_PATH, not_supported_unwinds, supported_run,
};

/// How many inputs the directory of `FUZZ_INPUTS_VARIABLE` holds, the last ones: `cargo xtask fuzz` replays them as one
/// command's arguments.
const INPUTS_MAX: u64 = 4_096;

/// A call of a generic function: the first one in a program has the check find the instances of all its files.
const GENERIC_CALL: &str = "const same := fn(value: $T) -> T {\n    return value;\n};\n\
                            const call := fn(value: u32) -> u32 {\n    return same(value);\n};\n";

/// Prepares a fuzzing process of `target`, whose body is `run`, from its wrapper's `init`: a later phase's panic unwinds
/// to the target, and the target has run over `std/` before libFuzzer times the first input.
pub fn target_start(target: &'static str, run: impl Fn(&[u8])) {
    not_supported_unwinds();
    let mut program = Program::new(target);
    program.directory = RealEnvironment::new().variable(FUZZ_INPUTS_VARIABLE).map(PathBuf::from);
    program_return(program);
    std_run(run);
}

/// Runs a target over a program that imports every file of `std/` and the prelude and calls a generic function. The
/// kept program then holds what else the first input to reach `std/` would pay for: the outlines and the declarations
/// every program reads.
pub fn std_run(run: impl Fn(&[u8])) {
    let imports = std_sources()
        .enumerate()
        .map(|(index, (path, _))| format!("const file_{index} := scope \"{}\";\n", path.with_extension("").display()));
    let source: String = std::iter::once("scope main;\n".to_owned()).chain(imports).collect();
    run(format!("{source}{GENERIC_CALL}").as_bytes());
}

/// What `work` gives over the program of the input `bytes`, `None` where its imports name what a later phase brings.
/// `work` catches a later phase's panic itself, `supported_run`; any panic that leaves it is a finding.
pub fn kept_run<Output>(target: &'static str, bytes: &[u8], work: impl Fn(Option<&Loaded>) -> Output) -> Output {
    let mut program = program_take(target);
    program.input_record(bytes);
    let message = match panic_hold_back(|| program.input_run(bytes, &work)) {
        Ok(output) => {
            program_return(program);
            return output;
        }
        Err(message) => message,
    };
    // What the panic left of the program is not kept.
    drop(program);
    Program::new(target).input_run(bytes, &work);
    panic!(
        "the input fails only after the inputs before it, a fault of the incremental database: {}",
        message.replace('\n', " ")
    );
}

// ------------------------------------------------------------------------------------------------------------ programs

thread_local! {
    /// The programs no input of the thread runs over now, one a target. They are dropped when the thread ends, the main
    /// one's before LeakSanitizer looks at the process: salsa keeps the address of a memo with a tag in it, which the
    /// sanitizer takes for none, so it would report what a program still holds as leaked. What it reports then is
    /// what no program freed.
    static PROGRAMS: RefCell<Vec<Program>> = const { RefCell::new(Vec::new()) };
}

struct Program {
    target: &'static str,
    platform: Platform,
    loaded: Loaded,
    /// Where its inputs are written, in a fuzzing process alone.
    directory: Option<PathBuf>,
    input_count: u64,
}

fn program_take(target: &'static str) -> Program {
    let kept = PROGRAMS.with_borrow_mut(|programs| {
        let index = programs.iter().position(|program| program.target == target)?;
        Some(programs.swap_remove(index))
    });
    kept.unwrap_or_else(|| Program::new(target))
}

fn program_return(program: Program) {
    PROGRAMS.with_borrow_mut(|programs| programs.push(program));
}

impl Program {
    /// A program that holds nothing yet, over a file system with the checkout's `std/` and the module beside the input.
    fn new(target: &'static str) -> Self {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        std_write(platform.files.as_ref(), Path::new(CHECK_STD_PATH));
        let (parts_path, parts) = CHECK_PARTS;
        platform.files.write(Path::new(parts_path), parts.as_bytes()).expect("the simulated file system writes");
        let layout = Layout {
            library: Library::of_scopes(CHECK_LIBRARY_PATH, &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let loaded = Loaded::new(layout, 1, &[PathBuf::from(CHECK_PATH)], SHADER_COMPILER);
        Self { target, platform, loaded, directory: None, input_count: 0 }
    }

    /// Writes the input to the directory, in place of the oldest once `INPUTS_MAX` are there.
    fn input_record(&mut self, bytes: &[u8]) {
        let Some(directory) = &self.directory else { return };
        let files = RealFileSystem::new();
        let path = |index: u64| directory.join(format!("{index:010}"));
        let written = files.write(&path(self.input_count), bytes);
        written.unwrap_or_else(|error| panic!("{} writes: {error}", path(self.input_count).display()));
        if let Some(oldest) = self.input_count.checked_sub(INPUTS_MAX) {
            files.remove_file(&path(oldest)).unwrap_or_else(|error| panic!("{}: {error}", path(oldest).display()));
        }
        self.input_count += 1;
    }

    fn input_run<Output>(&mut self, bytes: &[u8], work: &impl Fn(Option<&Loaded>) -> Output) -> Output {
        let is_loaded = supported_run(|| self.input_set(bytes)).is_some();
        work(is_loaded.then_some(&self.loaded))
    }

    /// Brings the program to the input, as the language server brings one to an edited document: the text is exchanged
    /// and the imports are followed again, which reads only the files the program never held.
    fn input_set(&mut self, bytes: &[u8]) {
        let path = PathBuf::from(CHECK_PATH);
        self.platform.files.write(&path, bytes).expect("the simulated file system writes");
        let database = &mut self.loaded.database;
        // A query that reached a later phase runs again, though the input is the one before.
        database.revision_begin();
        if database.file(&path).is_some() {
            database.apply_edit(&[path], vec![SourceText::read(bytes.to_vec())]);
        }
        self.loaded.refresh(&self.platform, &SimulatedExecutor::new(Seed(0)));
    }
}

// -------------------------------------------------------------------------------------------------- panics held back

thread_local! {
    static HOLDS_BACK: Cell<bool> = const { Cell::new(false) };
    static MESSAGE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs `work` and gives the place and message of its panic, unseen by the hook that stood before, libFuzzer's, which
/// aborts.
fn panic_hold_back<Output>(work: impl FnOnce() -> Output) -> Result<Output, String> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if HOLDS_BACK.get() {
                MESSAGE.set(info.to_string());
            } else {
                previous(info);
            }
        }));
    });
    HOLDS_BACK.set(true);
    let ran = catch_unwind(AssertUnwindSafe(work));
    HOLDS_BACK.set(false);
    ran.map_err(|_| MESSAGE.take())
}
