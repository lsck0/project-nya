//! `cargo xtask archives`, R-404: compiles every C library `nya` ships from the lists of its `vendor/<name>/SOURCE`
//! into `<target directory>/archives/<target>/<name>/`, which holds `lib<name>.a`, `link`, what the link takes after
//! it, and `licences.txt`. Sets that name one `archive` make it together. The compile runs in a patched copy of the pinned source over relative paths, with an empty
//! environment and the devenv's clang and headers, so the bytes depend on nothing else; their hash stands in
//! `vendor/archives.toml`. A failure is `ci: FAIL archives <library> <target>: <message>`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use xxhash_rust::xxh3::{Xxh3, xxh3_128};

use crate::counts::{files_list, jobs_at_once, parallel_map};
use crate::{Failures, stdout_write, target_directory, toml_parse};

const STEP: &str = "archives";
const VENDOR_PATH: &str = "vendor";
const SOURCE_FILE: &str = "SOURCE";
/// Each archive's hash per target, `[<target>] <name> = "<xxh3-128>"`.
const HASHES_PATH: &str = "vendor/archives.toml";
/// The clang without Nix's wrapper, the prefix of the headers, and the prefix whose `bin/` holds `llvm-ar`, all the
/// devenv's.
const CLANG_VARIABLE: &str = "NYA_ARCHIVE_CLANG";
const HEADERS_VARIABLE: &str = "NYA_ARCHIVE_HEADERS";
const LLVM_VARIABLE: &str = "LLVM_SYS_231_PREFIX";
/// What every archive is compiled with: a section per function and per object for `--gc-sections`, R-403, code any
/// executable or shared library takes, a frame pointer in every function so a stack trace walks through C, R-242, floats as
/// R-042 has them, R-013, and no source that reads the clock.
const FLAGS: &[&str] = &[
    "-O2",
    "-fPIC",
    "-ffunction-sections",
    "-fdata-sections",
    "-fno-omit-frame-pointer",
    "-mno-omit-leaf-frame-pointer",
    "-ffp-contract=off",
    "-nostdlibinc",
    "-Werror=date-time",
];
/// The directories the two builds of `--check` run in: names of two lengths, so a path that reaches the bytes shows.
const BUILD_DIRECTORIES: [&str; 2] = ["build/one", "build/another"];

/// The tools of the devenv.
struct Tools {
    clang: PathBuf,
    archiver: PathBuf,
    headers: PathBuf,
}

impl Tools {
    fn find() -> Result<Self, Failures> {
        let variable = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .ok_or_else(|| Failures::one(STEP, name, "is unset: enter the devenv, devenv shell"))
        };
        Ok(Self {
            clang: variable(CLANG_VARIABLE)?,
            archiver: variable(LLVM_VARIABLE)?.join("bin/llvm-ar"),
            headers: variable(HEADERS_VARIABLE)?,
        })
    }
}

/// A part's notice, a whole file or the lines of one.
#[derive(Debug, PartialEq, Eq)]
struct Notice {
    part: String,
    licence: String,
    file: String,
    lines: Option<(usize, usize)>,
}

/// One vendored set for one target, as its `SOURCE` states it.
#[derive(Debug, PartialEq, Eq)]
struct Recipe {
    name: String,
    /// The archive the set's objects go into: its own, or one it shares with other sets, `sqlite`.
    archive: String,
    /// The sets whose files this one includes, which stand beside its own in the build, `../<name>/`.
    beside: Vec<String>,
    /// `vendor/<name>`, which every other path is relative to but `system_includes`.
    directory: PathBuf,
    /// Upstream's directories and files and git's hashes of them.
    trees: Vec<(String, String)>,
    patches: Vec<String>,
    notices: Vec<Notice>,
    target: String,
    triple: String,
    archives: Vec<String>,
    system: Vec<String>,
    flags: Vec<String>,
    defines: Vec<String>,
    includes: Vec<String>,
    /// Under the headers' prefix.
    system_includes: Vec<String>,
    fallback_includes: Vec<String>,
    /// Files, or every file of one extension in a directory, `src/audio/*.c`, or anywhere below it, `src/**/*.c`.
    sources: Vec<String>,
}

/// A build's three files.
struct Built {
    archive: Vec<u8>,
    link: String,
    notices: String,
}

#[derive(Default)]
struct Options {
    check: bool,
    save: bool,
    /// The archives asked for, every one where none is named.
    names: Vec<String>,
}

/// `archives [name...]` builds what is not already there for the inputs it has, `--check` builds each archive twice, in
/// two directories, and compares the bytes, and `--save` records the hashes instead of comparing them.
pub fn archives_run(arguments: &[String]) -> Result<(), Failures> {
    let mut options = Options::default();
    for argument in arguments {
        match argument.as_str() {
            "--check" => options.check = true,
            "--save" => options.save = true,
            flag if flag.starts_with('-') => {
                return Err(Failures::one("xtask", STEP, format!("unknown argument {flag}")));
            }
            name => options.names.push(name.to_owned()),
        }
    }
    let tools = Tools::find()?;
    let mut hashes = hashes_read()?;
    let output = std::path::absolute(target_directory().join(STEP))
        .map_err(|error| Failures::one(STEP, target_directory().display(), error))?;
    let mut failures = Failures::default();
    let archives = archives_group(recipes_read(Path::new(VENDOR_PATH))?);
    if let Some(name) = options.names.iter().find(|name| !archives.keys().any(|(archive, _)| archive == *name)) {
        return Err(Failures::one("xtask", STEP, format!("no `{VENDOR_PATH}/*/{SOURCE_FILE}` builds `{name}`")));
    }
    let asked = |archive: &String| options.names.is_empty() || options.names.contains(archive);
    for ((archive, target), recipes) in archives.iter().filter(|((archive, _), _)| asked(archive)) {
        let place = format!("{archive} {target}:");
        match archive_make(recipes, &tools, &options, &mut hashes, &output) {
            Ok(line) => stdout_write(STEP, &format!("{STEP} {place} {line}\n"))?,
            Err(message) => failures.push(STEP, place, message),
        }
    }
    if failures.lines.is_empty() {
        for (archive, target) in archives.keys().filter(|(archive, _)| asked(archive)) {
            if let Err(message) = symbols_check(&archives, archive, target, &tools, &output) {
                failures.push(STEP, format!("{archive} {target}:"), message);
            }
        }
    }
    if options.save {
        fs::write(HASHES_PATH, hashes_text(&hashes)).map_err(|error| Failures::one(STEP, HASHES_PATH, error))?;
    }
    failures.into_result()
}

// ----------------------------------------------------------------------------------------------------------- recipes

/// The sets of each archive for each target, in the order of their directories.
fn archives_group(recipes: Vec<Recipe>) -> BTreeMap<(String, String), Vec<Recipe>> {
    let mut archives: BTreeMap<(String, String), Vec<Recipe>> = BTreeMap::new();
    for recipe in recipes {
        archives.entry((recipe.archive.clone(), recipe.target.clone())).or_default().push(recipe);
    }
    archives
}

/// Every library's recipes, one per target, by library and target. A vendored set without `[targets]`, headers alone,
/// has none.
fn recipes_read(vendor: &Path) -> Result<Vec<Recipe>, Failures> {
    let entries = fs::read_dir(vendor).map_err(|error| Failures::one(STEP, vendor.display(), error))?;
    let mut directories = Vec::new();
    for entry in entries {
        directories.push(entry.map_err(|error| Failures::one(STEP, vendor.display(), error))?.path());
    }
    directories.sort();
    let mut recipes = Vec::new();
    for directory in directories.into_iter().filter(|directory| directory.is_dir()) {
        let path = directory.join(SOURCE_FILE);
        let shown = path.to_string_lossy();
        let text = fs::read_to_string(&path).map_err(|error| Failures::one(STEP, &shown, error))?;
        let table = toml_parse(&shown, &text)?;
        recipes.extend(recipes_parse(&directory, &table).map_err(|message| Failures::one(STEP, &shown, message))?);
    }
    Ok(recipes)
}

fn recipes_parse(directory: &Path, table: &toml::Table) -> Result<Vec<Recipe>, String> {
    let Some(targets) = table.get("targets") else { return Ok(Vec::new()) };
    let targets = targets.as_table().ok_or("`targets` is no table")?;
    let trees = table.get("trees").and_then(toml::Value::as_table).ok_or("has no table `trees`")?;
    let mut recipes = Vec::new();
    for (target, entry) in targets {
        let entry = entry.as_table().ok_or_else(|| format!("`targets.{target}` is no table"))?;
        recipes.push(Recipe {
            name: text_of(table, "name")?,
            archive: text_of(table, if table.contains_key("archive") { "archive" } else { "name" })?,
            beside: if entry.contains_key("beside") { texts_of(entry, "beside")? } else { Vec::new() },
            directory: directory.to_path_buf(),
            trees: trees.keys().map(|tree| Ok((tree.clone(), text_of(trees, tree)?))).collect::<Result<_, String>>()?,
            patches: rows_of(table, "patches")?.map(|row| text_of(row?, "file")).collect::<Result<_, String>>()?,
            notices: rows_of(table, "licences")?.map(|row| notice_parse(row?)).collect::<Result<_, String>>()?,
            target: target.clone(),
            triple: text_of(entry, "triple")?,
            archives: texts_of(entry, "archives")?,
            system: texts_of(entry, "system")?,
            flags: texts_of(entry, "flags")?,
            defines: texts_of(entry, "defines")?,
            includes: texts_of(entry, "includes")?,
            system_includes: texts_of(entry, "system_includes")?,
            fallback_includes: texts_of(entry, "fallback_includes")?,
            sources: texts_of(entry, "sources")?,
        });
    }
    Ok(recipes)
}

fn notice_parse(row: &toml::Table) -> Result<Notice, String> {
    let lines = match row.get("lines") {
        None => None,
        Some(lines) => {
            let ends: Option<Vec<usize>> = lines
                .as_array()
                .and_then(|ends| ends.iter().map(|end| usize::try_from(end.as_integer()?).ok()).collect());
            match ends.as_deref() {
                Some(&[first, last]) if 0 < first && first <= last => Some((first, last)),
                _ => return Err("`lines` is no pair of a first and a last line".to_owned()),
            }
        }
    };
    // The side taken of an `OR` is the licence the part is used under.
    let licence = if row.contains_key("taken") { text_of(row, "taken")? } else { text_of(row, "licence")? };
    if licence.contains(" OR ") {
        return Err(format!("the licence `{licence}` leaves a choice and no `taken` states it"));
    }
    Ok(Notice { part: text_of(row, "part")?, licence, file: text_of(row, "file")?, lines })
}

fn text_of(table: &toml::Table, key: &str) -> Result<String, String> {
    table.get(key).and_then(toml::Value::as_str).map(str::to_owned).ok_or_else(|| format!("has no string `{key}`"))
}

fn texts_of(table: &toml::Table, key: &str) -> Result<Vec<String>, String> {
    table
        .get(key)
        .and_then(toml::Value::as_array)
        .and_then(|values| values.iter().map(|value| value.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| format!("has no list of strings `{key}`"))
}

/// The rows of the array of tables `key`, none where it is absent.
fn rows_of<'table>(
    table: &'table toml::Table,
    key: &str,
) -> Result<impl Iterator<Item = Result<&'table toml::Table, String>>, String> {
    let rows = match table.get(key) {
        None => &[],
        Some(rows) => rows.as_array().ok_or_else(|| format!("`{key}` is no array of tables"))?.as_slice(),
    };
    let message = format!("a row of `{key}` is no table");
    Ok(rows.iter().map(move |row| row.as_table().ok_or_else(|| message.clone())))
}

// ------------------------------------------------------------------------------------------------------------ hashes

type Hashes = BTreeMap<String, BTreeMap<String, String>>;

fn hashes_read() -> Result<Hashes, Failures> {
    if !Path::new(HASHES_PATH).exists() {
        return Ok(Hashes::new());
    }
    let table = toml_parse(HASHES_PATH, &crate::file_read(HASHES_PATH)?)?;
    let mut hashes = Hashes::new();
    for (target, rows) in &table {
        let rows =
            rows.as_table().ok_or_else(|| Failures::one(STEP, HASHES_PATH, format!("`{target}` is no table")))?;
        for name in rows.keys() {
            let hash = text_of(rows, name).map_err(|message| Failures::one(STEP, HASHES_PATH, message))?;
            hashes.entry(target.clone()).or_default().insert(name.clone(), hash);
        }
    }
    Ok(hashes)
}

fn hashes_text(hashes: &Hashes) -> String {
    let mut text =
        "# The xxh3-128 of every shipped archive per target, R-404, written by `cargo xtask archives --save`.\n"
            .to_owned();
    for (target, rows) in hashes {
        let _ = write!(text, "\n[{target}]\n");
        for (name, hash) in rows {
            let _ = writeln!(text, "{name} = \"{hash}\"");
        }
    }
    text
}

// ------------------------------------------------------------------------------------------------------------- build

/// Makes one library's archive under `output` and says what it did, or why it could not.
fn archive_make(
    recipes: &[Recipe],
    tools: &Tools,
    options: &Options,
    hashes: &mut Hashes,
    output: &Path,
) -> Result<String, String> {
    recipes.iter().try_for_each(trees_check)?;
    let Recipe { archive, target, .. } = &recipes[0];
    let directory = output.join(target).join(archive);
    let archive_path = directory.join(format!("lib{archive}.a"));
    let inputs_path = directory.join("inputs");
    let inputs = inputs_hash(recipes, tools)?;
    let recorded = hashes.get(target).and_then(|rows| rows.get(archive)).cloned();
    if !options.check
        && fs::read_to_string(&inputs_path).is_ok_and(|built| built == inputs)
        && fs::read(&archive_path).is_ok_and(|bytes| Some(hash_text(&bytes)) == recorded)
    {
        return Ok("is built".to_owned());
    }
    let built = archive_build(recipes, tools, &output.join(BUILD_DIRECTORIES[0]))?;
    if options.check && archive_build(recipes, tools, &output.join(BUILD_DIRECTORIES[1]))?.archive != built.archive {
        return Err("two builds differ, so the compile reads something its inputs do not state".to_owned());
    }
    let hash = hash_text(&built.archive);
    if options.save {
        hashes.entry(target.clone()).or_default().insert(archive.clone(), hash.clone());
    } else if recorded.as_ref() != Some(&hash) {
        let recorded = recorded.as_deref().unwrap_or("no hash");
        return Err(format!("hashes to {hash} and {HASHES_PATH} records {recorded}, R-404; --save records it"));
    }
    file_write(&archive_path, &built.archive)?;
    file_write(&directory.join("link"), built.link.as_bytes())?;
    file_write(&directory.join("licences.txt"), built.notices.as_bytes())?;
    // Last, so a build that stopped half way is no build.
    file_write(&inputs_path, inputs.as_bytes())?;
    Ok(format!("{} bytes, {hash}", built.archive.len()))
}

/// An archive and those it links always stand in one program, so no two of them may define one symbol, R-403.
fn symbols_check(
    archives: &BTreeMap<(String, String), Vec<Recipe>>,
    archive: &str,
    target: &str,
    tools: &Tools,
    output: &Path,
) -> Result<(), String> {
    let mut linked = vec![archive.to_owned()];
    let mut next = 0;
    while let Some(name) = linked.get(next).cloned() {
        let recipes = archives.get(&(name.clone(), target.to_owned()));
        let recipes = recipes.ok_or_else(|| format!("links `{name}`, which no `{SOURCE_FILE}` builds"))?;
        for needed in recipes.iter().flat_map(|recipe| &recipe.archives) {
            if !linked.contains(needed) {
                linked.push(needed.clone());
            }
        }
        next += 1;
    }
    let mut owners: BTreeMap<String, &str> = BTreeMap::new();
    for name in &linked {
        let mut list = Command::new(tools.archiver.with_file_name("llvm-nm"));
        list.args(["--defined-only", "--extern-only", "--no-weak", "--format=just-symbols"]);
        let path = output.join(target).join(name).join(format!("lib{name}.a"));
        for symbol in symbols_parse(&command_run(list.arg(path).env_clear())?) {
            if let Some(owner) = owners.insert(symbol.to_owned(), name)
                && owner != name
            {
                return Err(format!("`{owner}` and `{name}` both define `{symbol}` and are always linked together"));
            }
        }
    }
    Ok(())
}

/// The symbols of `llvm-nm`'s list, without the line that names each member, `<member>:`, and the empty ones.
fn symbols_parse(list: &str) -> impl Iterator<Item = &str> {
    list.lines().filter(|line| !line.is_empty() && !line.ends_with(':'))
}

/// Upstream's directories and files are the commit's, by git's own hashes of the index, and hold no change the index
/// lacks.
fn trees_check(recipe: &Recipe) -> Result<(), String> {
    for (tree, expected) in &recipe.trees {
        let path = recipe.directory.join(tree);
        let shown = path.display();
        let mut hash = Command::new("git");
        match path.is_file() {
            true => hash.arg("rev-parse").arg(format!(":{shown}")),
            false => hash.arg("write-tree").arg(format!("--prefix={shown}/")),
        };
        let found = command_run(&mut hash)?;
        if found.trim() != expected {
            return Err(format!("{shown} is git's {} and {SOURCE_FILE} pins {expected}", found.trim()));
        }
        let mut status = Command::new("git");
        status.args(["status", "--porcelain", "--untracked-files=all", "--ignored", "--"]).arg(&path);
        // The first column is the index against the last commit, the second the files against the index.
        let status = command_run(&mut status)?;
        if let Some(line) = status.lines().find(|line| line.as_bytes().get(1).is_some_and(|change| *change != b' ')) {
            return Err(format!("{shown} is not as upstream has it: {line}"));
        }
    }
    Ok(())
}

/// Everything the bytes depend on: the directories of the library and of what it includes, the flags of this file, and the tools, whose store paths
/// hold their hashes.
fn inputs_hash(recipes: &[Recipe], tools: &Tools) -> Result<String, String> {
    let mut files = Vec::new();
    for directory in build_directories(recipes)?.values() {
        files_list(directory, &mut files)?;
    }
    files.sort();
    let mut hasher = Xxh3::new();
    let mut part = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    for file in &files {
        part(file.as_os_str().as_encoded_bytes());
        part(&fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?);
    }
    for path in [&tools.clang, &tools.archiver, &tools.headers] {
        part(path.as_os_str().as_encoded_bytes());
    }
    FLAGS.iter().for_each(|flag| part(flag.as_bytes()));
    Ok(format!("{:032x}\n", hasher.digest128()))
}

/// The directories a build copies side by side, by name: the sets' own and those they include from.
fn build_directories(recipes: &[Recipe]) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut directories = BTreeMap::new();
    for recipe in recipes {
        let own = recipe.directory.file_name().and_then(OsStr::to_str).ok_or("a set's directory has no name")?;
        for name in recipe.beside.iter().map(String::as_str).chain([own]) {
            let directory = recipe.directory.with_file_name(name);
            if !directory.is_dir() {
                return Err(format!("`beside` names {}, which is no directory", directory.display()));
            }
            directories.insert(name.to_owned(), directory);
        }
    }
    Ok(directories)
}

fn archive_build(recipes: &[Recipe], tools: &Tools, directory: &Path) -> Result<Built, String> {
    directory_remove(directory)?;
    let tree = directory.join("tree");
    for (name, from) in build_directories(recipes)? {
        tree_copy(&from, &tree.join(name))?;
    }
    let objects = directory.join("objects");
    fs::create_dir_all(&objects).map_err(|error| format!("{}: {error}", objects.display()))?;
    // A set another one includes from is compiled in its own archive, so its patches belong to its own recipe alone.
    let mut jobs = Vec::new();
    for recipe in recipes {
        let name = recipe.directory.file_name().unwrap_or_default().to_string_lossy();
        let own = tree.join(name.as_ref());
        for patch in &recipe.patches {
            // The copy lies inside this repository's working tree; without the ceiling git would look for the index
            // there.
            let mut apply = Command::new("git");
            apply.args(["apply", patch]).current_dir(&own).env("GIT_CEILING_DIRECTORIES", &tree);
            command_run(&mut apply)?;
        }
        let arguments = compile_arguments(recipe, tools);
        for source in sources_list(&own, &recipe.sources)? {
            let object = format!("{name}-{}.o", source.trim_end_matches(".c").replace('/', "-"));
            let last = ["-c".to_owned(), source, "-o".to_owned()];
            jobs.push((object, own.clone(), [arguments.as_slice(), &last].concat()));
        }
    }
    let mut names: Vec<&String> = jobs.iter().map(|(object, ..)| object).collect();
    names.sort();
    if let Some(pair) = names.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(format!("two sources compile to `{}`", pair[0]));
    }
    let compiled = parallel_map(&jobs, jobs_at_once(), |(object, own, arguments)| {
        let mut compile = Command::new(&tools.clang);
        command_run(compile.args(arguments).arg(objects.join(object)).env_clear().current_dir(own))
    });
    compiled.into_iter().collect::<Result<Vec<String>, String>>()?;
    let archive_path = directory.join("archive.a");
    let mut archive = Command::new(&tools.archiver);
    // `D`: no times, owners or modes in the members.
    archive.arg("rcsD").arg(&archive_path).args(&names);
    command_run(archive.env_clear().current_dir(&objects))?;
    let bytes = fs::read(&archive_path).map_err(|error| format!("{}: {error}", archive_path.display()))?;
    let built = Built { archive: bytes, link: link_text(recipes), notices: notices_text(recipes)? };
    directory_remove(directory)?;
    Ok(built)
}

/// The compile's arguments but the source and the object. The headers' prefix is mapped away, so a file name in a
/// header's assertion holds no store path.
fn compile_arguments(recipe: &Recipe, tools: &Tools) -> Vec<String> {
    let headers = tools.headers.display();
    let mut arguments = vec![format!("--target={}", recipe.triple), format!("-ffile-prefix-map={headers}=headers")];
    arguments.extend(FLAGS.iter().map(|flag| (*flag).to_owned()));
    arguments.extend(recipe.flags.iter().cloned());
    arguments.extend(recipe.defines.iter().map(|define| format!("-D{define}")));
    arguments.extend(recipe.includes.iter().map(|include| format!("-I{include}")));
    let system = recipe.system_includes.iter().map(|include| format!("-isystem{headers}/{include}"));
    arguments.extend(system);
    arguments.extend(recipe.fallback_includes.iter().map(|include| format!("-idirafter{include}")));
    arguments
}

/// The files `patterns` name under `tree`, sorted; a pattern without a file is an error, since a pin that moved a
/// source away would drop it silently.
fn sources_list(tree: &Path, patterns: &[String]) -> Result<Vec<String>, String> {
    let mut sources = Vec::new();
    for pattern in patterns {
        let before = sources.len();
        match pattern.rsplit_once("*.") {
            None if tree.join(pattern).is_file() => sources.push(pattern.clone()),
            None => {}
            Some((directory, extension)) => {
                let (directory, below) = match directory.strip_suffix("**/") {
                    Some(directory) => (tree.join(directory), true),
                    None => (tree.join(directory), false),
                };
                let mut files = Vec::new();
                files_list(&directory, &mut files)?;
                for file in files {
                    if file.extension() == Some(OsStr::new(extension))
                        && (below || file.parent() == Some(directory.components().as_path()))
                    {
                        let relative = file.strip_prefix(tree).map_err(|error| format!("{pattern}: {error}"))?;
                        sources.push(relative.to_str().ok_or("a source's path is not UTF-8")?.to_owned());
                    }
                }
            }
        }
        if sources.len() == before {
            return Err(format!("the source `{pattern}` names no file"));
        }
    }
    sources.sort();
    if let Some(pair) = sources.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(format!("two sources name `{}`", pair[0]));
    }
    Ok(sources)
}

/// What `link.rs` of the backend reads: a line per library the link takes after this one, `archive <name>` for a
/// shipped one and `system <name>` for the platform's.
fn link_text(recipes: &[Recipe]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let archives = recipes.iter().flat_map(|recipe| &recipe.archives).map(|name| format!("archive {name}\n"));
    let system = recipes.iter().flat_map(|recipe| &recipe.system).map(|name| format!("system {name}\n"));
    for line in archives.chain(system) {
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.concat()
}

/// The notice of every part compiled in, each under its name and licence.
fn notices_text(recipes: &[Recipe]) -> Result<String, String> {
    let mut text = String::new();
    for (recipe, notice) in recipes.iter().flat_map(|recipe| recipe.notices.iter().map(move |notice| (recipe, notice)))
    {
        let path = recipe.directory.join(&notice.file);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let source = String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", path.display()))?;
        let body = match notice.lines {
            None => source.trim_end().to_owned(),
            Some((first, last)) => {
                let lines: Vec<&str> = source.lines().take(last).skip(first - 1).map(str::trim_end).collect();
                if lines.len() != last - first + 1 {
                    return Err(format!("{} has no line {last}", path.display()));
                }
                lines.join("\n")
            }
        };
        let separator = if text.is_empty() { "" } else { "\n" };
        let _ = writeln!(text, "{separator}{}: {}, {}\n\n{body}", recipe.name, notice.part, notice.licence);
    }
    Ok(text)
}

// ------------------------------------------------------------------------------------------------------------- files

fn hash_text(bytes: &[u8]) -> String {
    format!("{:032x}", xxh3_128(bytes))
}

/// Runs a command to its end and returns its stdout, or its first error line.
fn command_run(command: &mut Command) -> Result<String, String> {
    let program = Path::new(command.get_program()).file_name().map_or_else(String::new, |name| {
        let arguments = command.get_args().last().map(OsStr::to_string_lossy).unwrap_or_default();
        format!("{} .. {arguments}", name.to_string_lossy())
    });
    let output = command.output().map_err(|error| format!("{program} does not start: {error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = stderr.lines().find(|line| line.contains("error")).or_else(|| stderr.lines().next());
    Err(format!("{program}: {}", reason.unwrap_or("failed without a word")))
}

fn file_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn directory_remove(directory: &Path) -> Result<(), String> {
    match fs::remove_dir_all(directory) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {error}", directory.display())),
        _ => Ok(()),
    }
}

fn tree_copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    files_list(from, &mut files)?;
    for file in files {
        let relative = file.strip_prefix(from).map_err(|error| format!("{}: {error}", file.display()))?;
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        file_write(&to.join(relative), &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = "name = \"box\"\ntrees = { src = \"00\" }\n\
        [[patches]]\nfile = \"patches/one.patch\"\nreason = \"why\"\n\
        [[licences]]\npart = \"box\"\nlicence = \"MIT OR Unlicense\"\ntaken = \"MIT\"\nfile = \"src/box.c\"\nlines = [2, 3]\n\
        [targets.x86_64-linux-glibc]\ntriple = \"x86_64-unknown-linux-gnu\"\narchives = [\"lz4\"]\nsystem = [\"m\"]\n\
        flags = []\ndefines = [\"NDEBUG\"]\nincludes = [\"src\"]\nsystem_includes = [\"include\"]\n\
        fallback_includes = []\nsources = [\"src/*.c\"]\n";

    fn recipe(directory: &Path) -> Recipe {
        let table = RECORD.parse().expect("the record is TOML");
        recipes_parse(directory, &table).expect("the record is a recipe").remove(0)
    }

    fn fixture(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("nya-xtask-archives-{name}-{}", std::process::id()));
        directory_remove(&directory).expect("the last fixture goes");
        file_write(&directory.join("src/box.c"), b"/*\n * Copyright\n * Granted\n */\n").expect("a source writes");
        file_write(&directory.join("src/another.c"), b"int another;\n").expect("a source writes");
        file_write(&directory.join("src/box.h"), b"").expect("a header writes");
        directory
    }

    #[test]
    fn recipes_parse_reads_a_target_and_names_what_is_missing() {
        let recipe = recipe(Path::new("vendor/box"));
        assert_eq!((recipe.name.as_str(), recipe.target.as_str()), ("box", "x86_64-linux-glibc"));
        assert_eq!(recipe.notices[0].licence, "MIT", "the side taken of an OR");
        assert_eq!((recipe.archive.as_str(), recipe.beside.len()), ("box", 0));
        for (line, message) in [
            ("system = [\"m\"]\n", "has no list of strings `system`"),
            ("taken = \"MIT\"\n", "the licence `MIT OR Unlicense` leaves a choice and no `taken` states it"),
        ] {
            let table = RECORD.replace(line, "").parse().expect("the record is TOML");
            assert_eq!(recipes_parse(Path::new("vendor/box"), &table), Err(message.to_owned()));
        }
        let headers = "name = \"headers\"\n".parse().expect("the record is TOML");
        assert_eq!(recipes_parse(Path::new("vendor/headers"), &headers), Ok(Vec::new()));
    }

    #[test]
    fn sets_that_name_one_archive_make_it_together() {
        let part = |name: &str| {
            let text = RECORD.replace("name = \"box\"\n", &format!("name = \"{name}\"\narchive = \"boxes\"\n"));
            let table = text.parse().expect("the record is TOML");
            recipes_parse(&Path::new("vendor").join(name), &table).expect("the record is a recipe").remove(0)
        };
        let archives = archives_group(vec![part("one"), recipe(Path::new("vendor/box")), part("two")]);
        let names: Vec<(&str, usize)> = archives.iter().map(|((name, _), sets)| (name.as_str(), sets.len())).collect();
        assert_eq!(names, [("box", 1), ("boxes", 2)]);
        let together = &archives[&("boxes".to_owned(), "x86_64-linux-glibc".to_owned())];
        assert_eq!(link_text(together), "archive lz4\nsystem m\n", "each line once");
    }

    #[test]
    fn sources_list_sorts_and_refuses_a_pattern_without_a_file() {
        let directory = fixture("sources");
        let list = |pattern: &str| sources_list(&directory, &[pattern.to_owned()]);
        assert_eq!(list("src/*.c"), Ok(vec!["src/another.c".to_owned(), "src/box.c".to_owned()]));
        assert_eq!(list("src/box.c"), Ok(vec!["src/box.c".to_owned()]));
        assert_eq!(list("*.c"), Err("the source `*.c` names no file".to_owned()), "of the directory alone");
        assert_eq!(list("**/*.c"), list("src/*.c"), "and of every one below it");
        assert_eq!(list("src/*.cpp"), Err("the source `src/*.cpp` names no file".to_owned()));
        assert_eq!(list("src/gone.c"), Err("the source `src/gone.c` names no file".to_owned()));
        let twice = ["src/*.c".to_owned(), "src/box.c".to_owned()];
        assert_eq!(sources_list(&directory, &twice), Err("two sources name `src/box.c`".to_owned()));
        directory_remove(&directory).expect("the fixture goes");
    }

    #[test]
    fn notices_text_takes_the_stated_lines() {
        let directory = fixture("notices");
        let mut recipe = recipe(&directory);
        assert_eq!(
            notices_text(std::slice::from_ref(&recipe)),
            Ok("box: box, MIT\n\n * Copyright\n * Granted\n".to_owned())
        );
        recipe.notices[0].lines = Some((2, 9));
        assert!(notices_text(std::slice::from_ref(&recipe)).is_err_and(|message| message.ends_with("has no line 9")));
        directory_remove(&directory).expect("the fixture goes");
    }

    #[test]
    fn compile_arguments_hold_no_path_but_the_headers() {
        let tools = Tools { clang: "/clang".into(), archiver: "/llvm-ar".into(), headers: "/headers".into() };
        let arguments = compile_arguments(&recipe(Path::new("/checkout/vendor/box")), &tools);
        assert!(arguments.iter().all(|argument| !argument.contains("/checkout")), "{arguments:?}");
        assert!(arguments.contains(&"-ffile-prefix-map=/headers=headers".to_owned()), "{arguments:?}");
        assert!(arguments.contains(&"-isystem/headers/include".to_owned()), "{arguments:?}");
    }

    #[test]
    fn symbols_parse_reads_the_names_alone() {
        let symbols: Vec<&str> = symbols_parse("\nbox.o:\nbox_open\nbox_shut\n\nlid.o:\nlid\n").collect();
        assert_eq!(symbols, ["box_open", "box_shut", "lid"]);
    }

    #[test]
    fn hashes_text_is_read_back() {
        let mut hashes = Hashes::new();
        hashes.entry("x86_64-linux-glibc".to_owned()).or_default().insert("box".to_owned(), "00ff".to_owned());
        let table: toml::Table = hashes_text(&hashes).parse().expect("the text is TOML");
        assert_eq!(table["x86_64-linux-glibc"]["box"].as_str(), Some("00ff"));
    }
}
