//! Objects to one executable, R-011. Until lld links inside `nya`, P8, the system `cc` links, run through
//! `harness::sim::Processes`, so a simulated build scripts it and a refused spawn is a diagnostic naming the tool,
//! COMPILER_SPEC, Failure modes.
//!
//! The linker reads and writes files of the build's own under the object directory; the objects and the executable are
//! renamed onto their places after it.
//!
//! A shipped C library, R-403, is a directory under the toolchain's `archives/<target>/`, as `cargo xtask archives`
//! writes it, R-404: `lib<name>.a`, `link`, what follows it on the command line, and `licences.txt`. No list of them
//! stands here: what lies there is shipped.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use frontend::check::C_LIBRARY;
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::sim::{FileLock, Platform, ProcessCommand};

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

/// Links `objects` into the executable at `output`. The linker reads and writes files of this build's own under
/// `object_directory`, so no other build changes what it reads, and a link that succeeds renames the executable onto
/// `output` in one step: a reader or a start of `output` meets the old executable or the new one whole while another
/// link writes. The lock of the project's executables is held from the first look at the notices, so of two builds the
/// one that comes last leaves both its executable and its notices. A link that fails at any step leaves `output` the
/// last build's, or the one that another build made meanwhile. The objects lie at `object_directory/<module>.o`
/// afterwards, whether the linker took them or not.
///
/// The shipped `libraries` follow the objects, and what no call reaches of them is dropped, R-403. Their notices stand
/// beside `output` as `<output name>.licenses.txt`; a program that links none has no such file, R-404.
pub fn executable_link(
    platform: &Platform,
    objects: &[Object],
    libraries: &Libraries,
    object_directory: &Path,
    output: &Path,
) -> Result<(), LinkError> {
    executable_link_held(platform, ExecutableLink { objects, libraries, object_directory, output }).map(drop)
}

/// What `executable_link` takes beside the platform.
pub struct ExecutableLink<'link> {
    pub objects: &'link [Object],
    pub libraries: &'link Libraries,
    pub object_directory: &'link Path,
    pub output: &'link Path,
}

/// `executable_link`, whose lock is held until its caller drops it: until then `output` is the executable of this link.
pub fn executable_link_held<'platform>(
    platform: &'platform Platform,
    link: ExecutableLink<'_>,
) -> Result<ExecutableHeld<'platform>, LinkError> {
    let ExecutableLink { objects, libraries, object_directory, output } = link;
    let _owner = owner_enter(Owner::Link);
    let object_count = objects.len() as u64;
    let _span = harness::probe!("link", object_count);
    let linked = OwnFile::draw(platform, object_directory);
    let result = objects_link(objects, libraries, &linked).and_then(|()| {
        let held = ExecutableHeld::lock(platform, object_directory);
        executable_place(&linked, &libraries.notices, output).map(|()| held)
    });
    match &result {
        Ok(_) => {
            let bytes = objects.iter().map(|object| object.bytes.len() as u64).sum::<u64>();
            harness::log!(Level::Debug, "link.linked", object_count, bytes);
        }
        Err(error) => {
            harness::log!(Level::Debug, "link.failed", text = &error.to_string());
            linked.remove();
        }
    }
    result
}

/// An executable that no build replaces and no other run starts, since nobody else knows its name. It goes when it is
/// dropped, and one whose process was ended from outside stays, as a linker's own file does.
pub struct ExecutableOwn<'platform> {
    file: OwnFile<'platform>,
}

impl<'platform> ExecutableOwn<'platform> {
    /// Its name under `object_directory`, where nothing stands before `link`.
    pub fn draw(platform: &'platform Platform, object_directory: &Path) -> Self {
        Self { file: OwnFile::draw(platform, object_directory) }
    }

    pub fn path(&self) -> &Path {
        &self.file.path
    }

    /// Links `objects` as `executable_link` does. It is started where it is and never shipped, so no notices stand
    /// beside it.
    pub fn link(&self, objects: &[Object], libraries: &Libraries) -> Result<(), LinkError> {
        let _owner = owner_enter(Owner::Link);
        let object_count = objects.len() as u64;
        let _span = harness::probe!("link", object_count);
        objects_link(objects, libraries, &self.file)
    }
}

impl Drop for ExecutableOwn<'_> {
    fn drop(&mut self) {
        self.file.remove();
    }
}

/// The file in the object directory whose lock every build of the project takes to change its executables.
const LOCK_NAME: &str = "executables.lock";

/// The lock of a project's executables, `None` where its file system has none.
pub struct ExecutableHeld<'platform> {
    _lock: Option<Box<dyn FileLock + 'platform>>,
}

impl<'platform> ExecutableHeld<'platform> {
    /// A build links without the lock where there is none, as a network file system may refuse it.
    fn lock(platform: &'platform Platform, object_directory: &Path) -> Self {
        let lock = platform.files.lock(&object_directory.join(LOCK_NAME));
        let lock = lock.inspect_err(|error| harness::log!(Level::Warn, "link.not_locked", text = &error.to_string()));
        Self { _lock: lock.ok() }
    }
}

/// Links the objects to `linked` from files of their own beside it, then puts them in place. What the linker says of
/// them names their places.
fn objects_link(objects: &[Object], libraries: &Libraries, linked: &OwnFile<'_>) -> Result<(), LinkError> {
    let stored = ObjectFiles::store(linked, objects)?;
    let output = path_text(&linked.path)?;
    let ran = linker_run(linked.platform, &stored.paths, libraries, output);
    let placed = stored.place();
    ran.map_err(|error| stored.error_name(error))?;
    placed
}

/// Writes each object to `object_directory/<module>.o`, all a build for a target it cannot link yet does.
pub fn objects_write(platform: &Platform, objects: &[Object], object_directory: &Path) -> Result<(), LinkError> {
    let _owner = owner_enter(Owner::Link);
    ObjectFiles::store(&OwnFile::draw(platform, object_directory), objects)?.place()
}

const OWN_EXTENSION: &str = "link";
/// The most bytes of an object's `<index>.o`.
const OBJECT_NUMBER_BYTES: usize = "4294967295.o".len();

/// A file of one build alone, renamed onto its place once it is whole. It lies under the object directory, named by 16
/// hex digits of the platform's entropy, so no two builds write one file, and not by its place, whose name may leave no
/// room.
struct OwnFile<'platform> {
    platform: &'platform Platform,
    path: PathBuf,
}

impl<'platform> OwnFile<'platform> {
    fn draw(platform: &'platform Platform, object_directory: &Path) -> Self {
        let mut digits = [0u8; 8];
        platform.entropy.fill(&mut digits);
        let path = object_directory.join(format!("{:016x}.{OWN_EXTENSION}", u64::from_le_bytes(digits)));
        Self { platform, path }
    }

    /// Puts `bytes` at `place` in one step, so a reader there meets the last file or this one whole.
    fn bytes_place(&self, bytes: &[u8], place: &Path) -> Result<(), LinkError> {
        let written = self.platform.files.write(&self.path, bytes);
        let placed = written.and_then(|()| self.platform.files.rename(&self.path, place));
        placed.map_err(|error| {
            self.remove();
            write_error(place, error.to_string())
        })
    }

    fn remove(&self) {
        own_file_remove(self.platform, &self.path);
    }
}

/// Removes what a failed step wrote. The failure is already the error; a file that will not go is reported beside it in
/// the log.
fn own_file_remove(platform: &Platform, path: &Path) {
    if platform.files.exists(path)
        && let Err(error) = platform.files.remove_file(path)
    {
        harness::log!(Level::Warn, "link.output_kept", text = &error.to_string());
    }
}

/// The objects of one build in files of its own, `<the digits of its files>.<index>.o`, in the order of their modules'
/// names, so the executable is the same whatever order code generation finished in. The linker takes `paths`.
struct ObjectFiles<'link> {
    platform: &'link Platform,
    objects: Vec<&'link Object>,
    paths: Vec<String>,
}

impl<'link> ObjectFiles<'link> {
    /// Writes the objects beside `own`. The counters are of the objects written, those before a failed write included.
    fn store(own: &'link OwnFile<'_>, objects: &'link [Object]) -> Result<Self, LinkError> {
        let object_count = objects.len() as u64;
        let _span = harness::probe!("objects_write", object_count);
        let mut order: Vec<&Object> = objects.iter().collect();
        order.sort_by(|left, right| left.name.cmp(&right.name));
        if let Some(pair) = order.windows(2).find(|pair| pair[0].name == pair[1].name) {
            return Err(LinkError::DuplicateObject { name: pair[0].name.clone() });
        }
        let mut stored = Self { platform: own.platform, objects: order, paths: Vec::with_capacity(objects.len()) };
        let result = stored.objects_store(&own.path);
        let bytes = stored.objects[..stored.paths.len()].iter().map(|object| object.bytes.len() as u64);
        harness::counter!("link.objects", stored.paths.len() as u64);
        harness::counter!("link.bytes", bytes.sum::<u64>());
        if let Err(error) = result {
            stored.remove();
            return Err(error);
        }
        Ok(stored)
    }

    fn objects_store(&mut self, own: &Path) -> Result<(), LinkError> {
        let Some(first) = self.objects.first() else { return Ok(()) };
        let own_text =
            own.to_str().ok_or_else(|| write_error(&object_place(own, &first.name), PATH_NOT_UTF8.into()))?;
        let stem = own_text.trim_end_matches(OWN_EXTENSION);
        for (index, object) in self.objects.iter().enumerate() {
            let mut path = String::with_capacity(stem.len() + OBJECT_NUMBER_BYTES);
            let _infallible = write!(path, "{stem}{index}.o");
            if let Err(error) = self.platform.files.write(Path::new(&path), &object.bytes) {
                own_file_remove(self.platform, Path::new(&path));
                return Err(write_error(&object_place(own, &object.name), error.to_string()));
            }
            self.paths.push(path);
        }
        Ok(())
    }

    /// Renames each object onto its place, and removes the rest where one does not go.
    fn place(&self) -> Result<(), LinkError> {
        let name_bytes_max = self.objects.iter().map(|object| object.name.len()).max().unwrap_or(0);
        let own_bytes_max = self.paths.last().map_or(0, String::len);
        let mut place = PathBuf::with_capacity(own_bytes_max + name_bytes_max);
        place.extend(self.paths.first().and_then(|path| Path::new(path).parent()));
        for (object, path) in self.objects.iter().zip(&self.paths) {
            place.push(&object.name);
            place.as_mut_os_string().push(".o");
            if let Err(error) = self.platform.files.rename(Path::new(path), &place) {
                self.remove();
                return Err(write_error(&place, error.to_string()));
            }
            place.pop();
        }
        Ok(())
    }

    fn remove(&self) {
        for path in &self.paths {
            own_file_remove(self.platform, Path::new(path));
        }
    }

    /// The linker's error with each object under the name of its place, since a name of this build alone says nothing.
    fn error_name(&self, mut error: LinkError) -> LinkError {
        if let LinkError::Refused { stderr, .. } | LinkError::Failed { stderr, .. } = &mut error {
            for (object, path) in self.objects.iter().zip(&self.paths) {
                let own = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
                if stderr.contains(own) {
                    *stderr = stderr.replace(own, &format!("{}.o", object.name));
                }
            }
        }
        error
    }
}

/// `<module>.o` beside `own`.
fn object_place(own: &Path, module: &str) -> PathBuf {
    own.with_file_name(format!("{module}.o"))
}

/// Where the licence notices of what `output` links stand, R-404.
fn notices_path(output: &Path) -> PathBuf {
    let name = output.file_name().map_or_else(|| "executable".into(), |name| name.to_string_lossy());
    output.with_file_name(format!("{name}.licenses.txt"))
}

/// Puts the linked executable and the notices of what it links in place: new notices before it and the last ones away
/// after it, so no executable stands without its own. A rename may report an error after it took effect, so the file it
/// moved tells whose notices belong there. Where nothing locks, another build may do the same meanwhile, so what stands
/// there afterwards is replaced only where it is what this build expects, `stale`: its own notices after a failed
/// rename, those it found where it has none, or none where it has some.
fn executable_place(linked: &OwnFile<'_>, notices: &[u8], output: &Path) -> Result<(), LinkError> {
    let files = &linked.platform.files;
    let own = OwnFile { platform: linked.platform, path: linked.path.with_extension("notices") };
    let placed = PlacedNotices { own, place: notices_path(output) };
    let notices_last = placed.read()?;
    if !notices.is_empty() {
        placed.own.bytes_place(notices, &placed.place)?;
    }
    let renamed = files.rename(&linked.path, output);
    let is_placed = renamed.is_ok() || !files.exists(&linked.path);
    let wanted = if is_placed { notices } else { &notices_last };
    let stale: &[u8] = if !is_placed {
        notices
    } else if notices.is_empty() {
        &notices_last
    } else {
        &[]
    };
    if wanted != stale
        && let Err(kept) = placed.replace(stale, wanted)
    {
        harness::log!(Level::Warn, "link.notices_kept", text = &kept.to_string());
    }
    renamed.map_err(|error| write_error(output, error.to_string()))
}

/// The notices at `place`, which another build may change at any moment, and this build's own file for new ones.
struct PlacedNotices<'platform> {
    own: OwnFile<'platform>,
    place: PathBuf,
}

impl PlacedNotices<'_> {
    /// Empty where there are none, and where the executable's name is so long that theirs is no file's.
    fn read(&self) -> Result<Vec<u8>, LinkError> {
        match self.own.platform.files.read(&self.place) {
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidFilename) => Ok(Vec::new()),
            read => read.map_err(|error| write_error(&self.place, error.to_string())),
        }
    }

    /// Puts `notices` there, or removes the file where there are none, unless what stands there is not `stale`.
    fn replace(&self, stale: &[u8], notices: &[u8]) -> Result<(), LinkError> {
        if self.read()? != stale {
            return Ok(());
        }
        if !notices.is_empty() {
            return self.own.bytes_place(notices, &self.place);
        }
        match self.own.platform.files.remove_file(&self.place) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(write_error(&self.place, error.to_string())),
            _ => Ok(()),
        }
    }
}

const PATH_NOT_UTF8: &str = "the path is not UTF-8, which the linker's command line needs";

fn write_error(path: &Path, message: String) -> LinkError {
    LinkError::Write { path: path.to_path_buf(), message }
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
    path.to_str().map(str::to_owned).ok_or_else(|| write_error(path, PATH_NOT_UTF8.to_owned()))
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
