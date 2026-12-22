//! The builds the differentials compare with their oracles: a nya program compiled through the frontend and backend to
//! an object the harness links with clang-built C, for `tests/c_abi/`, and the same build with a planted lowering bug,
//! the standing test that the differential of R-346 finds what it exists to find, PROJECT_SPEC, P1a; beside them the
//! clang the C side is built with, held to the release `benches/budgets.toml [tools]` pins.

use std::path::Path;

use harness::sim::{Platform, ProcessCommand};

const BUDGETS_PATH: &str = "benches/budgets.toml";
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
/// symbol the entry, with `planted` lowered into it when given; an error program's diagnostics as text otherwise.
pub fn object_build(
    _platform: &Platform,
    _source_path: &Path,
    _planted: Option<PlantedBug>,
    _object_path: &Path,
) -> Result<(), String> {
    Err("not supported yet: P1a".to_owned())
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
    c_link(platform, Path::new("clang"), inputs, output, directory)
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

/// Whether the clang on `PATH` is the LLVM release `benches/budgets.toml [tools]` pins, the version rule of R-346's
/// twin, read from the current directory.
pub fn clang_version_check(platform: &Platform) -> Result<(), String> {
    let text = platform.files.read(Path::new(BUDGETS_PATH)).map_err(|error| format!("{BUDGETS_PATH}: {error}"))?;
    let budgets: toml::Table =
        toml::from_str(&String::from_utf8_lossy(&text)).map_err(|error| format!("{BUDGETS_PATH}: {error}"))?;
    let pinned = budgets.get("tools").and_then(|tools| tools.get("llvm")).and_then(toml::Value::as_str);
    let pinned = pinned.ok_or_else(|| format!("{BUDGETS_PATH} pins no llvm under [tools]"))?;
    let clang = Path::new("clang");
    let printed = process_run(platform, clang, &["--version".to_owned()], Path::new("."))?.succeeded(clang)?;
    let printed = String::from_utf8_lossy(&printed);
    let first_line = printed.lines().next().unwrap_or("");
    if !first_line.contains(&format!("clang version {pinned}")) {
        return Err(format!("clang is not {pinned}: {first_line}"));
    }
    Ok(())
}
