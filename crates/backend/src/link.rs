//! Objects to one executable, R-011. Until lld links inside `nya`, P8, the system `cc` links, run through
//! `harness::sim::Processes`, so a simulated build scripts it and a refused spawn is a diagnostic naming the tool,
//! COMPILER_SPEC, Failure modes.
//!
//! Objects are written under the build's object directory by module name and handed to the linker sorted by that
//! name, so the executable is the same whatever order code generation finished in.

use std::fmt;
use std::path::{Path, PathBuf};

use harness::log::Level;
use harness::sim::{Platform, ProcessCommand};

use crate::codegen_llvm::Object;

/// The linker until P8.
pub const LINKER: &str = "cc";
/// The linker flag of the control link alone, which gives C's start files the `main` no object of it defines.
pub const CONTROL_MAIN: &str = "-Wl,--defsym=main=0";
/// The flags around the control link's objects, which has it copy each file as data and read nothing in it. The linker
/// names each file's data by its path, every byte but a letter or digit as `_`, so two files may give one name.
const CONTROL_DATA: [&str; 2] = ["-Wl,--allow-multiple-definition,--format=binary", "-Wl,--format=default"];
/// The exit code of `cc` for objects its `ld` refuses; clang gives any other for an `ld` a signal ended.
const REFUSED_CODE: i32 = 1;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LinkError {
    /// An object or the output could not be written, or its path is not UTF-8, which the linker's command line needs.
    Write { path: PathBuf, message: String },
    /// Two objects share a name, so one would overwrite the other's file.
    DuplicateObject { name: String },
    /// The linker did not start.
    Spawn { tool: String, message: String },
    /// The linker ran and refused the objects, a symbol nothing defines or one that is no function among the reasons;
    /// what it wrote to standard error.
    Refused { tool: String, stderr: String },
    /// The linker ran and failed over anything else, its own death or a file it could not write among them; its exit
    /// code, `None` for a signal, and what it wrote to standard error.
    Failed { tool: String, code: Option<i32>, stderr: String },
}

impl LinkError {
    /// The tool the error names, `None` for the errors before the linker runs.
    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::Write { .. } | Self::DuplicateObject { .. } => None,
            Self::Spawn { tool, .. } | Self::Refused { tool, .. } | Self::Failed { tool, .. } => Some(tool),
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write { path, message } => write!(formatter, "{} could not be written: {message}", path.display()),
            Self::DuplicateObject { name } => write!(formatter, "two objects are named `{name}`"),
            Self::Spawn { tool, message } => write!(formatter, "the linker `{tool}` could not run: {message}"),
            Self::Refused { tool, stderr } => {
                write!(formatter, "the linker `{tool}` refused the program: {}", stderr.trim_end())
            }
            Self::Failed { tool, code: Some(code), stderr } => {
                write!(formatter, "the linker `{tool}` failed with exit code {code}: {}", stderr.trim_end())
            }
            Self::Failed { tool, code: None, stderr } => {
                write!(formatter, "the linker `{tool}` was ended by a signal: {}", stderr.trim_end())
            }
        }
    }
}

impl std::error::Error for LinkError {}

/// Links `objects` into the executable at `output`, writing each object to `object_directory/<module>.o` through the
/// platform's files first. The linker writes a path of its own under `object_directory`, `<output name>.<16 hex
/// digits>.link`, the digits drawn from the platform's entropy, and a link that succeeds renames it onto `output` in
/// one step, so a reader or a start of `output` meets the old executable or the new one whole while another link
/// writes. A link that fails at any step, before the linker runs too, removes its own path and `output`, so it never
/// leaves an executable that looks current.
pub fn executable_link(
    platform: &Platform,
    objects: &[Object],
    object_directory: &Path,
    output: &Path,
) -> Result<(), LinkError> {
    let object_count = objects.len() as u64;
    let _span = harness::probe!("link", object_count);
    let linked = link_path(platform, object_directory, output);
    let result = objects_write(platform, objects, object_directory).and_then(|paths| {
        linker_run(platform, &paths, path_text(&linked)?)?;
        platform.files.rename(&linked, output).map_err(|error| write_error(output, error.to_string()))
    });
    match &result {
        Ok(()) => {
            let bytes = objects.iter().map(|object| object.bytes.len() as u64).sum::<u64>();
            harness::log!(Level::Debug, "link.linked", object_count, bytes);
        }
        Err(error) => harness::log!(Level::Debug, "link.failed", text = &error.to_string()),
    }
    if result.is_err() {
        for path in [linked.as_path(), output] {
            // The failure is already the error; a file that will not go is reported beside it in the log.
            if platform.files.exists(path)
                && let Err(error) = platform.files.remove_file(path)
            {
                harness::log!(Level::Warn, "link.output_kept", text = &error.to_string());
            }
        }
    }
    result
}

/// Writes each object to `object_directory/<module>.o` and returns the paths in name order, the linker's arguments; all
/// a build for a target it cannot link yet does. The counters are of the objects written, those before a failed write
/// included.
pub fn objects_write(
    platform: &Platform,
    objects: &[Object],
    object_directory: &Path,
) -> Result<Vec<String>, LinkError> {
    let object_count = objects.len() as u64;
    let _span = harness::probe!("objects_write", object_count);
    let mut arguments = Vec::with_capacity(objects.len() + 2);
    let mut bytes = 0;
    let result = objects_store(platform, objects, object_directory, &mut arguments, &mut bytes);
    harness::counter!("link.objects", arguments.len() as u64);
    harness::counter!("link.bytes", bytes);
    result.map(|()| arguments)
}

/// Writes the objects in name order, adding each one's path to `arguments` and its size to `bytes` once it is written.
fn objects_store(
    platform: &Platform,
    objects: &[Object],
    object_directory: &Path,
    arguments: &mut Vec<String>,
    bytes: &mut u64,
) -> Result<(), LinkError> {
    let mut order: Vec<&Object> = objects.iter().collect();
    order.sort_by(|left, right| left.name.cmp(&right.name));
    if let Some(pair) = order.windows(2).find(|pair| pair[0].name == pair[1].name) {
        return Err(LinkError::DuplicateObject { name: pair[0].name.clone() });
    }
    for object in order {
        let path = object_directory.join(format!("{}.o", object.name));
        let text = path_text(&path)?;
        platform.files.write(&path, &object.bytes).map_err(|error| write_error(&path, error.to_string()))?;
        arguments.push(text);
        *bytes += object.bytes.len() as u64;
    }
    Ok(())
}

fn write_error(path: &Path, message: String) -> LinkError {
    LinkError::Write { path: path.to_path_buf(), message }
}

/// The path the linker writes before the rename onto `output`: under `object_directory`, named by `output`'s file
/// name and 16 hex digits of the platform's entropy, so two links of one output never write one file.
fn link_path(platform: &Platform, object_directory: &Path, output: &Path) -> PathBuf {
    let mut digits = [0u8; 8];
    platform.entropy.fill(&mut digits);
    let name = output.file_name().map_or_else(|| "executable".into(), |name| name.to_string_lossy());
    object_directory.join(format!("{name}.{:016x}.link", u64::from_le_bytes(digits)))
}

/// Links `objects` into `linked`, the linker's spawn failure or its failure the error naming it. `cc` exits 1 alike for
/// objects its `ld` refuses, a file that did not write and, gcc's, an `ld` that died, and what it prints holds the
/// program's own symbols and paths, so exit codes alone tell them apart. A failed link runs once more, since objects
/// are refused every time and a signal comes once; then a control follows, the same linker writing the same path from
/// the same files, each copied whole as data, which no object can make it refuse. The objects are at fault when the
/// link was refused twice and the control succeeds; a missing tool, start file or library, an unreadable object and a
/// full disk fail the control as well.
fn linker_run(platform: &Platform, objects: &[String], linked: String) -> Result<(), LinkError> {
    // temporary(system_cc_link): until P8
    let run = |arguments: Vec<String>| {
        platform.processes.run(&ProcessCommand {
            program: PathBuf::from(LINKER),
            arguments,
            directory: None,
            environment: Vec::new(),
        })
    };
    let output = ["-o".to_owned(), linked];
    let link = [objects, &output].concat();
    let tool = LINKER.to_owned();
    let ran = match run(link.clone()) {
        Err(error) => return Err(LinkError::Spawn { tool, message: error.to_string() }),
        Ok(ran) if ran.code == Some(0) => return Ok(()),
        Ok(ran) => ran,
    };
    let [data, default] = CONTROL_DATA.map(str::to_owned);
    let control = [&[CONTROL_MAIN.to_owned(), data][..], objects, &[default], &output].concat();
    let exits = |arguments, code| run(arguments).is_ok_and(|ran| ran.code == Some(code));
    let refused = ran.code == Some(REFUSED_CODE) && exits(link, REFUSED_CODE) && exits(control, 0);
    let stderr = String::from_utf8_lossy(&ran.stderr).into_owned();
    Err(if refused { LinkError::Refused { tool, stderr } } else { LinkError::Failed { tool, code: ran.code, stderr } })
}

/// The path as the linker's argument; one that is not UTF-8 is a write error, never a lossy stand-in.
fn path_text(path: &Path) -> Result<String, LinkError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| write_error(path, "the path is not UTF-8, which the linker's command line needs".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_the_linker() {
        let spawn = LinkError::Spawn { tool: LINKER.to_owned(), message: "not found".to_owned() };
        assert_eq!(spawn.tool(), Some("cc"));
        assert_eq!(LinkError::DuplicateObject { name: "main".to_owned() }.tool(), None);
        assert!(spawn.to_string().contains("`cc`"));
        let failed = LinkError::Failed { tool: LINKER.to_owned(), code: Some(1), stderr: "undefined\n".to_owned() };
        assert_eq!(failed.to_string(), "the linker `cc` failed with exit code 1: undefined");
        let refused = LinkError::Refused { tool: LINKER.to_owned(), stderr: "undefined\n".to_owned() };
        assert_eq!(refused.tool(), Some("cc"));
        assert_eq!(refused.to_string(), "the linker `cc` refused the program: undefined");
    }
}
