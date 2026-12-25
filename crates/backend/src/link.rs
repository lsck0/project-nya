//! Objects to one executable, R-011. Until lld links inside `nya`, P8, the system `cc` links, run through
//! `harness::sim::Processes`, so a simulated build scripts it and a refused spawn is a diagnostic naming the tool,
//! COMPILER_SPEC, Failure modes.
//!
//! Objects are written under the build's object directory by module name and handed to the linker sorted by that
//! name, so the executable is the same whatever order code generation finished in.
//!
//! A shipped C library, R-403, is a directory under the toolchain's `archives/<target>/`, as `cargo xtask archives`
//! writes it, R-404: `lib<name>.a`, `link`, what follows it on the command line, and `licences.txt`. No list of them
//! stands here: what lies there is shipped.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use frontend::check::C_LIBRARY;
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::sim::{Platform, ProcessCommand};

use crate::codegen_llvm::{Object, Target};

/// The linker until P8.
pub const LINKER: &str = "cc";
/// The linker flag of the control link alone, which gives C's start files the `main` no object of it defines.
pub const CONTROL_MAIN: &str = "-Wl,--defsym=main=0";
/// The flags around the control link's objects, which has it copy each file as data and read nothing in it. The linker
/// names each file's data by its path, every byte but a letter or digit as `_`, so two files may give one name.
const CONTROL_DATA: [&str; 2] = ["-Wl,--allow-multiple-definition,--format=binary", "-Wl,--format=default"];
/// The exit code of `cc` for objects its `ld` refuses; clang gives any other for an `ld` a signal ended.
const REFUSED_CODE: i32 = 1;
/// The toolchain's directory of shipped archives, and the variable that names it for tests, over every other place.
pub const ARCHIVES_DIRECTORY: &str = "archives";
pub const ARCHIVES_VARIABLE: &str = "NYA_ARCHIVES";
/// What an archive's `link` file calls a shipped library and one of the platform's.
const LINK_ARCHIVE: &str = "archive";
const LINK_SYSTEM: &str = "system";
/// How deep the shipped libraries take from each other; the toolchain ships fewer.
const LIBRARY_DEPTH_MAX: usize = 64;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LinkError {
    /// An object or the output could not be written, or its path is not UTF-8, which the linker's command line needs.
    Write { path: PathBuf, message: String },
    /// Two objects share a name, so one would overwrite the other's file.
    DuplicateObject { name: String },
    /// A shipped library's files are missing or do not read, which is the toolchain's fault, not the program's.
    Library { name: String, message: String },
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
            Self::Write { .. } | Self::DuplicateObject { .. } | Self::Library { .. } => None,
            Self::Spawn { tool, .. } | Self::Refused { tool, .. } | Self::Failed { tool, .. } => Some(tool),
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write { path, message } => write!(formatter, "{} could not be written: {message}", path.display()),
            Self::DuplicateObject { name } => write!(formatter, "two objects are named `{name}`"),
            Self::Library { name, message } => {
                write!(formatter, "the shipped C library `{name}` could not be read: {message}")
            }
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

/// The shipped libraries of one link: their archives, each before those it takes something from, then the platform's
/// libraries, and the licence notices of all of them, R-404.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Libraries {
    archives: Vec<String>,
    /// The linker's flags of the target's row, then the platform's libraries.
    system: Vec<String>,
    notices: Vec<u8>,
}

/// The names of the libraries shipped under `archives` for `target`, R-403; none where the directory is absent.
pub fn libraries_shipped(platform: &Platform, target: &Target, archives: &Path) -> BTreeSet<String> {
    let _owner = owner_enter(Owner::Link);
    let entries = platform.files.read_dir(&archives.join(target.archives_directory)).unwrap_or_default();
    entries.iter().filter_map(|path| Some(path.file_name()?.to_str()?.to_owned())).collect()
}

/// Reads what linking `names` for `target` takes from the shipped `archives`, the libraries they depend on among it.
pub fn libraries_read(
    platform: &Platform,
    target: &Target,
    archives: &Path,
    names: &BTreeSet<String>,
) -> Result<Libraries, LinkError> {
    let _owner = owner_enter(Owner::Link);
    let directory = archives.join(target.archives_directory);
    let mut walk = LibraryWalk { platform, directory, visited: BTreeSet::new(), finished: Vec::new() };
    // The linker finds the platform's own without a name.
    for name in names.iter().filter(|name| *name != C_LIBRARY) {
        walk.library_visit(name)?;
    }
    // A library is finished after everything it depends on, so the reverse puts it before them.
    walk.finished.reverse();
    if walk.finished.is_empty() {
        return Ok(Libraries::default());
    }
    // temporary(system_cc_link): until P8
    let flags = target.section_collection.iter().chain(target.library_collection);
    let mut libraries = Libraries { system: flags.map(|flag| format!("-Wl,{flag}")).collect(), ..Libraries::default() };
    let [before, after] = target.system_library;
    for library in walk.finished {
        libraries.archives.push(library.archive);
        for name in library.system {
            let argument = format!("{before}{name}{after}");
            libraries.system.retain(|known| *known != argument);
            libraries.system.push(argument);
        }
        if !libraries.notices.is_empty() {
            libraries.notices.push(b'\n');
        }
        libraries.notices.extend(library.notices);
    }
    Ok(libraries)
}

struct ShippedLibrary {
    archive: String,
    system: Vec<String>,
    notices: Vec<u8>,
}

const _: () = assert!(size_of::<ShippedLibrary>() == 72);

/// The depth-first walk over the libraries' `link` files.
struct LibraryWalk<'platform> {
    platform: &'platform Platform,
    directory: PathBuf,
    visited: BTreeSet<String>,
    finished: Vec<ShippedLibrary>,
}

/// A library whose own files are read, while those it takes something from are visited.
struct OpenLibrary {
    name: String,
    library: ShippedLibrary,
    dependencies: std::vec::IntoIter<String>,
}

const _: () = assert!(size_of::<OpenLibrary>() == 128);

impl LibraryWalk<'_> {
    /// Finishes `name` after every library it takes something from, at any depth.
    fn library_visit(&mut self, name: &str) -> Result<(), LinkError> {
        let mut open: Vec<OpenLibrary> = self.library_open(name)?.into_iter().collect();
        while let Some(last) = open.last_mut() {
            if let Some(dependency) = last.dependencies.next() {
                let dependent = last.name.clone();
                let Some(opened) = self.library_open(&dependency)? else { continue };
                if open.len() == LIBRARY_DEPTH_MAX {
                    let message = format!("`{dependent}` takes it, more than {LIBRARY_DEPTH_MAX} libraries deep");
                    return Err(LinkError::Library { name: dependency, message });
                }
                open.push(opened);
            } else if let Some(done) = open.pop() {
                self.finished.push(done.library);
            }
        }
        Ok(())
    }

    /// Reads the library's own files, or gives `None` for one visited before.
    fn library_open(&mut self, name: &str) -> Result<Option<OpenLibrary>, LinkError> {
        if !self.visited.insert(name.to_owned()) {
            return Ok(None);
        }
        let directory = self.directory.join(name);
        let failure = |message: String| LinkError::Library { name: name.to_owned(), message };
        let read = |file: &str| {
            let path = directory.join(file);
            self.platform.files.read(&path).map_err(|error| failure(format!("{}: {error}", path.display())))
        };
        let link = String::from_utf8(read("link")?).map_err(|_| failure("its `link` file is not UTF-8".to_owned()))?;
        let notices = read("licences.txt")?;
        let archive = path_text(&directory.join(format!("lib{name}.a")))?;
        let mut dependencies = Vec::new();
        let mut system = Vec::new();
        for line in link.lines() {
            match line.split_once(' ') {
                Some((LINK_ARCHIVE, other)) => dependencies.push(other.to_owned()),
                Some((LINK_SYSTEM, other)) => system.push(other.to_owned()),
                _ => return Err(failure(format!("its `link` file holds the line `{line}`"))),
            }
        }
        let library = ShippedLibrary { archive, system, notices };
        Ok(Some(OpenLibrary { name: name.to_owned(), library, dependencies: dependencies.into_iter() }))
    }
}

/// Links `objects` into the executable at `output`, writing each object to `object_directory/<module>.o` through the
/// platform's files first. The linker writes a path of its own under `object_directory`, `<16 hex digits>.link`, the
/// digits drawn from the platform's entropy, and a link that succeeds renames it onto `output` in one step, so a reader
/// or a start of `output` meets the old executable or the new one whole while another link writes. A link that fails at
/// any step, before the linker runs too, removes its own path and `output`, so it never leaves an executable that looks
/// current.
///
/// The shipped `libraries` follow the objects, and what no call reaches of them is dropped, R-403. Their notices stand
/// beside `output` as `<output name>.licenses.txt`, written first, so no executable stands without them; a program that
/// links none has no such file, R-404.
pub fn executable_link(
    platform: &Platform,
    objects: &[Object],
    libraries: &Libraries,
    object_directory: &Path,
    output: &Path,
) -> Result<(), LinkError> {
    let _owner = owner_enter(Owner::Link);
    let object_count = objects.len() as u64;
    let _span = harness::probe!("link", object_count);
    let linked = link_path(platform, object_directory);
    let notices = notices_path(output);
    let result = objects_write(platform, objects, object_directory).and_then(|paths| {
        linker_run(platform, &paths, libraries, path_text(&linked)?)?;
        notices_write(platform, &libraries.notices, &notices)?;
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
        for path in [linked.as_path(), output, &notices] {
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
    let _owner = owner_enter(Owner::Link);
    let object_count = objects.len() as u64;
    let _span = harness::probe!("objects_write", object_count);
    let mut arguments = Vec::with_capacity(objects.len() + 2);
    let mut bytes = 0;
    let result = objects_store(platform, objects, object_directory, &mut arguments, &mut bytes);
    harness::counter!("link.objects", arguments.len() as u64);
    harness::counter!("link.bytes", bytes);
    result.map(|()| arguments)
}

/// Where the licence notices of what `output` links stand, R-404.
fn notices_path(output: &Path) -> PathBuf {
    let name = output.file_name().map_or_else(|| "executable".into(), |name| name.to_string_lossy());
    output.with_file_name(format!("{name}.licenses.txt"))
}

/// Writes the notices to `path`, or removes the last link's where this one has none.
fn notices_write(platform: &Platform, notices: &[u8], path: &Path) -> Result<(), LinkError> {
    let written = if !notices.is_empty() {
        platform.files.write(path, notices)
    } else if platform.files.exists(path) {
        platform.files.remove_file(path)
    } else {
        Ok(())
    };
    written.map_err(|error| write_error(path, error.to_string()))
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
        let text = object_path(object_directory, &object.name)?;
        let path = Path::new(&text);
        platform.files.write(path, &object.bytes).map_err(|error| write_error(path, error.to_string()))?;
        arguments.push(text);
        *bytes += object.bytes.len() as u64;
    }
    Ok(())
}

/// `object_directory/<name>.o` as the linker's argument, gathered in the memory of the argument itself.
fn object_path(object_directory: &Path, name: &str) -> Result<String, LinkError> {
    let extension = ".o";
    let mut path = PathBuf::with_capacity(object_directory.as_os_str().len() + 1 + name.len() + extension.len());
    path.push(object_directory);
    path.push(name);
    path.as_mut_os_string().push(extension);
    path.into_os_string().into_string().or_else(|path| path_text(Path::new(&path)))
}

fn write_error(path: &Path, message: String) -> LinkError {
    LinkError::Write { path: path.to_path_buf(), message }
}

/// The path the linker writes before the rename onto its output: under `object_directory`, named by 16 hex digits of
/// the platform's entropy, so two links never write one file, and not by the output, whose name may leave no room.
fn link_path(platform: &Platform, object_directory: &Path) -> PathBuf {
    let mut digits = [0u8; 8];
    platform.entropy.fill(&mut digits);
    object_directory.join(format!("{:016x}.link", u64::from_le_bytes(digits)))
}

/// Links `objects` and `libraries` into `linked`, the linker's spawn failure or its failure the error naming it. `cc`
/// exits 1 alike for objects its `ld` refuses, a file that did not write and, gcc's, an `ld` that died, and what it
/// prints holds the program's own symbols and paths, so exit codes alone tell them apart. A failed link runs once more,
/// since objects are refused every time and a signal comes once; then a control follows, the same linker writing the
/// same path from the same files, each object and archive copied whole as data, which none can make it refuse. The
/// objects are at fault when the link was refused twice and the control succeeds; a missing tool, start file or
/// library, an unreadable object and a full disk fail the control as well.
fn linker_run(platform: &Platform, objects: &[String], libraries: &Libraries, linked: String) -> Result<(), LinkError> {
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
    let link = || [objects, &libraries.archives, &libraries.system, &output].concat();
    let tool = LINKER.to_owned();
    let ran = match run(link()) {
        Err(error) => return Err(LinkError::Spawn { tool, message: error.to_string() }),
        Ok(ran) if ran.code == Some(0) => return Ok(()),
        Ok(ran) => ran,
    };
    let [data, default] = CONTROL_DATA.map(str::to_owned);
    let copied = [objects, &libraries.archives].concat();
    let control = [&[CONTROL_MAIN.to_owned(), data][..], &copied, &[default], &libraries.system, &output].concat();
    let exits = |arguments, code| run(arguments).is_ok_and(|ran| ran.code == Some(code));
    let refused = ran.code == Some(REFUSED_CODE) && exits(link(), REFUSED_CODE) && exits(control, 0);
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
