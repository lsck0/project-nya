//! The builds the differentials compare with their oracles: a nya program compiled through the frontend and backend to
//! an object the harness links with clang-built C, for `tests/c_abi/`, and the same build with a planted lowering bug,
//! the standing test that the differential of R-346 finds what it exists to find, PROJECT_SPEC, P1a; beside them the
//! clang the C side is built with, held to the release `benches/budgets.toml [tools]` pins.

use std::path::Path;
#[cfg(feature = "backend")]
use std::path::PathBuf;
#[cfg(feature = "backend")]
use std::sync::Arc;

#[cfg(feature = "backend")]
use backend::codegen_llvm::{CodegenOptions, Object, modules_generate};
#[cfg(feature = "backend")]
use backend::ir::Module;
#[cfg(feature = "backend")]
use backend::lower::{function_hash, program_lower};
#[cfg(feature = "backend")]
use frontend::diagnostic::{Format, LineIndex, Severity, SourceView, diagnostic_render};
#[cfg(feature = "backend")]
use frontend::loader::{self, Layout, Library, Loaded};
#[cfg(feature = "backend")]
use frontend::project::Projects;
#[cfg(feature = "backend")]
use harness::NotSupported;
#[cfg(feature = "backend")]
use harness::jobs::{Executor, SimulatedExecutor};
use harness::sim::{Platform, ProcessCommand};

#[cfg(feature = "backend")]
use crate::checkout::SHADER_COMPILER;

const BUDGETS_PATH: &str = "benches/budgets.toml";
/// The checkout's `lib/`, the last place `loader::library_directory` looks.
#[cfg(feature = "backend")]
const LIBRARY_CHECKOUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib");
/// The clang of the LLVM the compiler links, whatever `PATH` holds.
pub const CLANG: &str = concat!(env!("LLVM_SYS_231_PREFIX"), "/bin/clang");
const CLANG_FLAGS: &[&str] = &["-std=c17", "-O0"];

/// A lowering bug the build plants on request, each a standing CI test of the differential, PROJECT_SPEC, P1a.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlantedBug {
    /// A signed `<` lowered as an unsigned compare.
    SignedLessAsUnsignedCompare,
    /// An unsigned subtraction checked with the signed overflow flag.
    UnsignedSubtractionSignedOverflowCheck,
}

/// Compiles the nya program at `source_path` on `platform` to an object for the host at `object_path`, its C `main`
/// symbol the entry, with `planted` lowered into it when given; an error program's diagnostics as text otherwise. The
/// jobs run on the `SimulatedExecutor` of the platform's seed, and the objects of several modules are made one by
/// clang's relocatable link.
#[cfg(feature = "backend")]
pub fn object_build(
    platform: &Platform,
    source_path: &Path,
    planted: Option<PlantedBug>,
    object_path: &Path,
) -> Result<(), String> {
    if planted.is_some() {
        return Err("a planted lowering bug is not supported yet: P1a".to_owned());
    }
    let objects = objects_generate(platform, source_path)?;
    if let [object] = objects.as_slice() {
        return object_write(platform, object_path, object);
    }
    let directory = object_path.with_extension("parts");
    let mut words = vec!["-r".to_owned(), "-o".to_owned(), object_path.to_string_lossy().into_owned()];
    for object in &objects {
        let path = directory.join(format!("{}.o", object.name));
        object_write(platform, &path, object)?;
        words.push(path.to_string_lossy().into_owned());
    }
    let clang = Path::new(CLANG);
    process_run(platform, clang, &words, Path::new("."))?.succeeded(clang).map(|_| ())
}

#[cfg(feature = "backend")]
fn object_write(platform: &Platform, path: &Path, object: &Object) -> Result<(), String> {
    platform.files.write(path, &object.bytes).map_err(|error| format!("{} does not write: {error}", path.display()))
}

/// A program loaded and checked without an error.
#[cfg(feature = "backend")]
pub struct CheckedProgram {
    pub loaded: Loaded,
    /// Its root file.
    pub root: PathBuf,
    /// The form of a later phase that the check of a file met.
    pub unsupported: Option<NotSupported>,
}

/// Loads and checks the program at `source_path` on `executor`, or gives its errors in the short form of R-336.
#[cfg(feature = "backend")]
pub fn program_load(
    platform: &Platform,
    executor: &dyn Executor,
    source_path: &Path,
) -> Result<CheckedProgram, String> {
    let current = platform.environment.current_directory();
    let current = current.map_err(|error| format!("the current directory cannot be read: {error}"))?;
    let library = loader::library_directory(platform, Path::new(LIBRARY_CHECKOUT));
    let place = Projects::new(platform.files.as_ref(), &library).file_place(source_path, &current);
    let root = place.file;
    let layout = Layout { library: Library::listed(platform.files.as_ref(), library), project: place.directory };
    let mut loaded = loader::load(platform, executor, layout, &root, SHADER_COMPILER);
    loaded.database.code_hasher_install(function_hash);
    let mut errors = String::new();
    let mut unsupported: Option<NotSupported> = None;
    for &file in loaded.database.files() {
        let path = loaded.database.path(file).to_string_lossy();
        let source = loaded.database.text(file).bytes();
        let lines = LineIndex::new(source);
        let views = [SourceView { path: &path, source, lines: &lines }];
        let (diagnostics, form) = loaded.file_check(file);
        unsupported = unsupported.or(form);
        for diagnostic in diagnostics {
            if diagnostic.severity == Severity::Error {
                errors.push_str(&diagnostic_render(&diagnostic, &views, Format::Short, false));
            }
        }
    }
    if errors.is_empty() { Ok(CheckedProgram { loaded, root, unsupported }) } else { Err(errors) }
}

/// The objects of the program at `source_path`, one per LLVM module, or its errors in the short form of R-336.
#[cfg(feature = "backend")]
fn objects_generate(platform: &Platform, source_path: &Path) -> Result<Vec<Object>, String> {
    let executor = SimulatedExecutor::new(platform.seed);
    let modules = modules_lower(platform, &executor, source_path)?;
    let generated = modules_generate(&executor, modules, &CodegenOptions::host());
    generated.into_iter().map(|result| result.map_err(|error| error.to_string())).collect()
}

/// The lowered modules of the program at `source_path`, one per file, checked and lowered on `executor`, or its errors
/// in the short form of R-336.
#[cfg(feature = "backend")]
pub fn modules_lower(
    platform: &Platform,
    executor: &dyn Executor,
    source_path: &Path,
) -> Result<Vec<Arc<Module>>, String> {
    let CheckedProgram { loaded, root, unsupported } = program_load(platform, executor, source_path)?;
    if let Some(phase) = unsupported.map(|form| form.0).or_else(|| loaded.database.phase_awaited()) {
        return Err(format!("{} is not supported yet: {phase}", root.display()));
    }
    let modules = program_lower(&loaded, &root, |path| path.to_string_lossy().into_owned());
    if !modules.iter().any(|module| module.entry.is_some()) {
        return Err(format!("{} declares no `main := fn()`", root.display()));
    }
    Ok(modules)
}

/// Evaluates the compile time constant `name` of the nya program at `source_path` on `platform` in the compile time
/// interpreter for `target`, one `<arch>-<os>` pair of R-012, and returns its bytes as the constant serializer of
/// R-070 lays them out for that target, padding zero; the program's diagnostics as text otherwise. The golden
/// `type_info` test of P3 compares them with the host executable's own, PROJECT_SPEC, P3.
pub fn constant_interpret(
    _platform: &Platform,
    _source_path: &Path,
    _target: &str,
    _name: &str,
) -> Result<Vec<u8>, String> {
    harness::not_supported("P3")
}

/// What one process did: its standard output, its exit code, `None` when a signal ended it, and its standard error.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Run {
    pub stdout: Vec<u8>,
    pub exit_code: Option<i32>,
    pub stderr: Vec<u8>,
}

impl Run {
    /// The first line the process wrote to standard error, empty when it wrote none.
    pub fn stderr_first_line(&self) -> String {
        String::from_utf8_lossy(&self.stderr).lines().next().unwrap_or("").to_owned()
    }

    /// Its standard output when it exited 0, or why not, naming `program`.
    pub fn succeeded(self, program: &Path) -> Result<Vec<u8>, String> {
        if self.exit_code == Some(0) {
            return Ok(self.stdout);
        }
        Err(format!(
            "{} exited {:?}: {}{}",
            program.display(),
            self.exit_code,
            String::from_utf8_lossy(&self.stdout),
            String::from_utf8_lossy(&self.stderr)
        ))
    }
}

/// Runs `program` with `arguments` in `directory` to its end, or says why it did not run.
pub fn process_run(platform: &Platform, program: &Path, arguments: &[String], directory: &Path) -> Result<Run, String> {
    let command = ProcessCommand {
        program: program.to_path_buf(),
        arguments: arguments.to_vec(),
        directory: Some(directory.to_path_buf()),
        environment: Vec::new(),
    };
    let output =
        platform.processes.run(&command).map_err(|error| format!("{} did not run: {error}", program.display()))?;
    Ok(Run { stdout: output.stdout, exit_code: output.code, stderr: output.stderr })
}

/// Builds and links `inputs`, C17 sources or objects, into the executable `output` with clang at `-O0`.
pub fn clang_link(platform: &Platform, inputs: &[&Path], output: &Path, directory: &Path) -> Result<(), String> {
    c_link(platform, Path::new(CLANG), inputs, output, directory)
}

/// Builds and links `inputs`, C17 sources or objects, into the executable `output` with the C compiler `compiler` at
/// `-O0`: clang, or the system `cc` the aggregate C ABI differential builds with until P8, PROJECT_SPEC, P3.
pub fn c_link(
    platform: &Platform,
    compiler: &Path,
    inputs: &[&Path],
    output: &Path,
    directory: &Path,
) -> Result<(), String> {
    let mut words: Vec<String> = CLANG_FLAGS.iter().map(|flag| (*flag).to_owned()).collect();
    words.extend(inputs.iter().map(|path| path.to_string_lossy().into_owned()));
    words.extend(["-o".to_owned(), output.to_string_lossy().into_owned()]);
    process_run(platform, compiler, &words, directory)?.succeeded(compiler).map(|_| ())
}

/// Whether `CLANG` is the LLVM release `benches/budgets.toml [tools]` pins, the version rule of R-346's
/// twin, read from the current directory.
pub fn clang_version_check(platform: &Platform) -> Result<(), String> {
    let text = platform.files.read(Path::new(BUDGETS_PATH)).map_err(|error| format!("{BUDGETS_PATH}: {error}"))?;
    let budgets: toml::Table =
        toml::from_str(&String::from_utf8_lossy(&text)).map_err(|error| format!("{BUDGETS_PATH}: {error}"))?;
    let pinned = budgets.get("tools").and_then(|tools| tools.get("llvm")).and_then(toml::Value::as_str);
    let pinned = pinned.ok_or_else(|| format!("{BUDGETS_PATH} pins no llvm under [tools]"))?;
    let clang = Path::new(CLANG);
    let printed = process_run(platform, clang, &["--version".to_owned()], Path::new("."))?.succeeded(clang)?;
    let first_line = String::from_utf8_lossy(&printed).lines().next().unwrap_or("").to_owned();
    if !first_line.contains(&format!("clang version {pinned}")) {
        return Err(format!("clang is not {pinned}: {first_line}"));
    }
    Ok(())
}
