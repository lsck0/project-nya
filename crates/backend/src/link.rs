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

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LinkError {
    /// An object or the output could not be written, or its path is not UTF-8, which the linker's command line needs.
    Write { path: PathBuf, message: String },
    /// Two objects share a name, so one would overwrite the other's file.
    DuplicateObject { name: String },
    /// The linker did not start.
    Spawn { tool: String, message: String },
    /// The linker ran and failed; its exit code, `None` for a signal, and what it wrote to standard error.
    Failed { tool: String, code: Option<i32>, stderr: String },
}

impl LinkError {
    /// The tool the error names, `None` for the errors before the linker runs.
    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::Write { .. } | Self::DuplicateObject { .. } => None,
            Self::Spawn { tool, .. } | Self::Failed { tool, .. } => Some(tool),
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write { path, message } => write!(formatter, "{} could not be written: {message}", path.display()),
            Self::DuplicateObject { name } => write!(formatter, "two objects are named `{name}`"),
            Self::Spawn { tool, message } => write!(formatter, "the linker `{tool}` could not run: {message}"),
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
/// platform's files first. The output path is emptied before the link and removed when it fails, so a failed link
/// never leaves an executable that looks current.
pub fn executable_link(
    platform: &Platform,
    objects: &[Object],
    object_directory: &Path,
    output: &Path,
) -> Result<(), LinkError> {
    let object_count = objects.len() as u64;
    let _span = harness::probe!("link", object_count);
    let mut order: Vec<&Object> = objects.iter().collect();
    order.sort_by(|left, right| left.name.cmp(&right.name));
    if let Some(pair) = order.windows(2).find(|pair| pair[0].name == pair[1].name) {
        return Err(LinkError::DuplicateObject { name: pair[0].name.clone() });
    }
    let mut arguments = vec!["-o".to_owned(), path_text(output)?];
    let mut bytes = 0u64;
    for object in order {
        let path = object_directory.join(format!("{}.o", object.name));
        let text = path_text(&path)?;
        platform
            .files
            .write(&path, &object.bytes)
            .map_err(|error| LinkError::Write { path: path.clone(), message: error.to_string() })?;
        bytes += object.bytes.len() as u64;
        arguments.push(text);
    }
    platform
        .files
        .write(output, &[])
        .map_err(|error| LinkError::Write { path: output.to_path_buf(), message: error.to_string() })?;
    // temporary(system_cc_link): until P8
    let command =
        ProcessCommand { program: PathBuf::from(LINKER), arguments, directory: None, environment: Vec::new() };
    let result = match platform.processes.run(&command) {
        Err(error) => Err(LinkError::Spawn { tool: LINKER.to_owned(), message: error.to_string() }),
        Ok(ran) if ran.code == Some(0) => Ok(()),
        Ok(ran) => Err(LinkError::Failed {
            tool: LINKER.to_owned(),
            code: ran.code,
            stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
        }),
    };
    match &result {
        Ok(()) => harness::log!(Level::Debug, "link.linked", object_count, bytes),
        Err(error) => harness::log!(Level::Debug, "link.failed", text = &error.to_string()),
    }
    harness::counter!("link.objects", object_count);
    harness::counter!("link.bytes", bytes);
    if result.is_err() && platform.files.exists(output) {
        // The failure is already the error; a placeholder that will not go is reported beside it in the log.
        if let Err(error) = platform.files.remove_file(output) {
            harness::log!(Level::Warn, "link.output_kept", text = &error.to_string());
        }
    }
    result
}

/// The path as the linker's argument; one that is not UTF-8 is a write error, never a lossy stand-in.
fn path_text(path: &Path) -> Result<String, LinkError> {
    path.to_str().map(str::to_owned).ok_or_else(|| LinkError::Write {
        path: path.to_path_buf(),
        message: "the path is not UTF-8, which the linker's command line needs".to_owned(),
    })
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
    }
}
