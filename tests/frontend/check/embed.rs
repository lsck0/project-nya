//! `crates/frontend/src/check/embed.rs`: `file.embed`, R-105, from the loader's read to the constant's bytes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use backend::lower::spirv_compile;
use frontend::database::{Database, EmbedContent, EmbedKey, Instance};
use frontend::diagnostic::{Code, Diagnostic};
use frontend::loader::{Layout, Library, Loaded, load};
use harness::jobs::SimulatedExecutor;
use harness::sim::{Platform, Seed};

use crate::check::{LIBRARY_PATH, STD_PATH, platform_with_std};

/// The checkout's prelude beside a `std/file` that declares `embed` alone: what the checkout's own imports is ahead of
/// the checker, and a program that reaches it is refused for that.
fn platform_with_embed() -> Platform {
    let platform = platform_with_std(Seed(0));
    let file = "scope file;\n\n@intrinsic(\"file.embed\")\npub const embed := fn(path: String) -> Slice(*u8);\n";
    let path = Path::new(STD_PATH).join("file.nl");
    platform.files.write(&path, file.as_bytes()).expect("the simulated file system writes");
    platform
}

/// The bytes of the `Slice(*u8)` constant that the file at `path` declares as `name`.
fn bytes_of_constant(database: &Database, path: &str, name: &str) -> Vec<u8> {
    let file = database.files().iter().find(|&&file| database.path(file) == Path::new(path)).expect("the file loads");
    let summary = database.file_summary(*file);
    let found = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
    let constant = Instance::of(database, *found.expect("the name is declared"));
    let evaluation = database.constant_value(constant);
    let value = evaluation.outcome.as_ref().unwrap_or_else(|failure| panic!("{name} has a value: {failure:?}"));
    let [pointer] = value.objects()[0].pointers.as_slice() else { panic!("a slice holds one pointer") };
    let count = u64::from_le_bytes(value.bytes()[8..16].try_into().expect("a slice's second word is its count"));
    let object = &value.objects()[pointer.object as usize];
    object.bytes[pointer.target as usize..][..count as usize].to_vec()
}

/// R-105: a path is relative to its calling file, whatever bytes the file holds, and an edit reaches the constant.
#[test]
fn an_embedded_file_is_an_input_of_its_constant() {
    let platform = platform_with_embed();
    let main = "scope main;\n\nconst file := scope \"std/file\";\nconst words := scope \"src/words\";\n\n\
                const PICTURE := file.embed(\"data/picture.png\");\nconst EMPTY := file.embed(\"data/empty\");\n\n\
                const words_count := fn() -> u64 {\n    return words.WORDS.count;\n};\n";
    let words = "scope words;\n\nconst file := scope \"std/file\";\n\n\
                 pub const WORDS := file.embed(\"data/words.txt\");\n";
    let picture = [0x89, b'P', b'N', b'G', 0, 0xff, b'\n'];
    for (path, bytes) in [
        ("/project/main.nl", main.as_bytes()),
        ("/project/src/words.nl", words.as_bytes()),
        ("/project/data/picture.png", &picture),
        ("/project/data/empty", b""),
        ("/project/src/data/words.txt", b"beside the caller"),
        ("/project/data/words.txt", b"beside the root"),
    ] {
        platform.files.write(Path::new(path), bytes).expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let mut loaded =
        load(&platform, &SimulatedExecutor::new(Seed(1)), layout, Path::new("/project/main.nl"), spirv_compile);
    let reported = |loaded: &Loaded| -> Vec<Diagnostic> {
        loaded.files.iter().flat_map(|held| loaded.file_check(held.file).0).collect()
    };
    assert_eq!(reported(&loaded), []);
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "PICTURE"), picture);
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "EMPTY"), b"");
    assert_eq!(bytes_of_constant(&loaded.database, "/project/src/words.nl", "WORDS"), b"beside the caller");

    let key = EmbedKey { directory: PathBuf::from("/project/src"), path: "data/words.txt".to_owned() };
    loaded.database.embeds_apply(BTreeMap::from([(key, EmbedContent::Bytes(b"edited".as_slice().into()))]));
    assert_eq!(bytes_of_constant(&loaded.database, "/project/src/words.nl", "WORDS"), b"edited");
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "PICTURE"), picture);
}

/// R-105, R-271: a call that a template's quote holds is that template's, so its path starts at the template's file,
/// not at the file of the use, also where the call begins with an operand the user wrote.
#[test]
fn an_embed_in_a_quote_is_relative_to_its_template() {
    let platform = platform_with_embed();
    let main = "scope main;\n\nconst file := scope \"std/file\";\nconst logo := scope \"forms/logo\";\n\n\
                const OWN := file.embed(\"a.txt\");\n\nconst LOGO := (logo 1);\n\n\
                const PICTURE := (picture_of file);\n";
    let logo = "scope logo;\n\nconst file := scope \"std/file\";\nconst meta := scope \"std/meta\";\n\n\
                pub const (logo _) := fn($size: meta.Code) -> meta.Code {\n    \
                return quote { file.embed(\"a.txt\") };\n};\n\n\
                pub const (picture_of _) := fn($module: meta.Code) -> meta.Code {\n    \
                return quote { $module.embed(\"a.txt\") };\n};\n";
    for (path, text) in [
        ("/project/main.nl", main),
        ("/project/forms/logo.nl", logo),
        ("/project/a.txt", "beside the use"),
        ("/project/forms/a.txt", "beside the template"),
    ] {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(1)), layout, Path::new("/project/main.nl"), spirv_compile);
    assert_eq!(loaded.file_check(loaded.files[0].file).0, []);
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "OWN"), b"beside the use");
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "LOGO"), b"beside the template");
    assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "PICTURE"), b"beside the template");
}

/// R-105: the toolchain's `engine/` stands beside its `std/`, outside the project. Its files embed their
/// own, and a file of the project embeds none of them.
#[test]
fn a_file_of_the_engine_embeds_its_own() {
    let platform = platform_with_embed();
    let engine = PathBuf::from(STD_PATH).with_file_name("engine");
    let icon = engine.join("window/icon.png");
    let main = format!(
        "scope main;\n\nconst file := scope \"std/file\";\nconst window := scope \"engine/window/icon\";\n\n\
         const ICON_COUNT := window.ICON.count;\n\nconst TAKEN := file.embed(\"..{}\");\n",
        icon.display()
    );
    let window = "scope icon;\n\nconst file := scope \"std/file\";\n\npub const ICON := file.embed(\"icon.png\");\n";
    let window_path = engine.join("window/icon.nl");
    for (path, text) in [(Path::new("/project/main.nl"), main.as_str()), (&window_path, window), (&icon, "an icon")] {
        platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(1)), layout, Path::new("/project/main.nl"), spirv_compile);
    let window_path = window_path.to_str().expect("the path is text");
    assert_eq!(bytes_of_constant(&loaded.database, window_path, "ICON"), b"an icon");
    let found = loaded.file_check(loaded.files[0].file).0;
    let [diagnostic] = found.as_slice() else { panic!("one error: {found:?}") };
    assert_eq!(diagnostic.code, Code::ImportUnresolved);
    assert!(diagnostic.message.contains("does not own"), "{}", diagnostic.message);
}

/// R-105: the error of a file outside the project says which directory was taken for the project's, and why.
#[test]
fn a_file_outside_the_project_is_told_the_root_that_was_taken() {
    let main = "scope main;\n\nconst file := scope \"std/file\";\n\nconst LOGO := file.embed(\"../../logo.png\");\n";
    for (has_build_file, reason) in [
        (false, "no directory above this file holds a `build.nl`, so the project is `/work/examples/hello` alone"),
        (true, "`/work/examples/hello` is the project, since it holds the nearest `build.nl`"),
    ] {
        let platform = platform_with_embed();
        let build = has_build_file.then_some(("/work/examples/hello/build.nl", "scope build;\n"));
        for (path, text) in
            [("/work/examples/hello/main.nl", main), ("/work/logo.png", "a logo")].into_iter().chain(build)
        {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
        }
        let project = PathBuf::from("/work/examples/hello");
        let layout = Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project };
        let main_path = Path::new("/work/examples/hello/main.nl");
        let loaded = load(&platform, &SimulatedExecutor::new(Seed(1)), layout, main_path, spirv_compile);
        let file = loaded.database.file(main_path).expect("main is loaded");
        let found = loaded.file_check(file).0;
        let [diagnostic] = found.as_slice() else { panic!("one error: {found:?}") };
        assert_eq!(diagnostic.code, Code::ImportUnresolved);
        let owned = "`/work/logo.png`, which this file's project, `/work/examples/hello`, does not own";
        assert!(diagnostic.message.contains(owned), "{}", diagnostic.message);
        assert!(diagnostic.notes.iter().any(|note| note.text.contains(reason)), "{:?}", diagnostic.notes);
    }
}

/// R-105: a file of `std/` that a program imports is read by its outline alone, which names what it embeds.
#[test]
fn an_outlined_file_of_std_embeds_its_own() {
    let platform = platform_with_embed();
    let main = "scope main;\n\nconst reload := scope \"std/http/reload\";\n\n\
                const script_count := fn() -> u64 {\n    return reload.SCRIPT.count;\n};\n";
    let reload =
        "scope reload;\n\nconst file := scope \"std/file\";\n\npub const SCRIPT := file.embed(\"reload.js\");\n";
    let reload_path = Path::new(STD_PATH).join("http/reload.nl");
    let script_path = Path::new(STD_PATH).join("http/reload.js");
    for (path, text) in [(Path::new("/project/main.nl"), main), (&reload_path, reload), (&script_path, "a script")] {
        platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(1)), layout, Path::new("/project/main.nl"), spirv_compile);
    let database = &loaded.database;
    let file = database.files().iter().find(|&&file| database.path(file) == reload_path).expect("the file loads");
    assert!(database.is_outlined(*file), "the file is read by its outline");
    assert_eq!(loaded.file_check(loaded.files[0].file).0, []);
    let reload_path = reload_path.to_str().expect("the path is text");
    assert_eq!(bytes_of_constant(database, reload_path, "SCRIPT"), b"a script");
}

/// R-105: what no repository but the caller's own may give, by `..`, a symbolic link, a package's directory or an
/// absolute path, and a file that is not there are each one error naming the path.
#[test]
fn a_file_outside_the_caller_s_repository_is_not_embedded() {
    let cases = [
        ("../secret.txt", Code::ImportUnresolved, "/secret.txt"),
        ("data/link.txt", Code::ImportUnresolved, "/secret.txt"),
        ("data/linked/secret.txt", Code::ImportUnresolved, "/outside/secret.txt"),
        ("vendor/host/owner/thing/key.txt", Code::ImportUnresolved, "/project/vendor/host/owner/thing/key.txt"),
        ("vendor/loose.txt", Code::ImportUnresolved, "/project/vendor/loose.txt"),
        ("/project/data/inside.txt", Code::ImportUnresolved, "/project/data/inside.txt"),
        ("data/missing.txt", Code::ReadFailed, "data/missing.txt"),
    ];
    for (path, code, named) in cases {
        let platform = platform_with_embed();
        let main = format!(
            "scope main;\n\nconst file := scope \"std/file\";\n\nconst INSIDE := file.embed(\"data/inside.txt\");\n\n\
             const GIVEN := file.embed(\"{path}\");\n"
        );
        for (written, bytes) in [
            ("/project/main.nl", main.as_str()),
            ("/project/data/inside.txt", "inside"),
            ("/project/vendor/host/owner/thing/.git", "gitdir: elsewhere"),
            ("/project/vendor/host/owner/thing/key.txt", "a key"),
            ("/project/vendor/loose.txt", "no package's"),
            ("/secret.txt", "a secret"),
            ("/outside/secret.txt", "a secret"),
        ] {
            platform.files.write(Path::new(written), bytes.as_bytes()).expect("the simulated file system writes");
        }
        for (target, link) in [("/secret.txt", "link.txt"), ("../../outside", "linked")] {
            let link = Path::new("/project/data").join(link);
            platform.files.symlink(Path::new(target), &link).expect("the link is made");
        }
        let layout = Layout {
            library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let loaded =
            load(&platform, &SimulatedExecutor::new(Seed(1)), layout, Path::new("/project/main.nl"), spirv_compile);
        let found = loaded.file_check(loaded.files[0].file).0;
        let [diagnostic] = found.as_slice() else { panic!("{path} is one error: {found:?}") };
        assert_eq!(diagnostic.code, code, "{path}");
        assert!(diagnostic.message.contains(named), "{path}: {}", diagnostic.message);
        assert!(!diagnostic.message.contains("R-"), "no message names a requirement: {}", diagnostic.message);
        assert_eq!(bytes_of_constant(&loaded.database, "/project/main.nl", "INSIDE"), b"inside");
    }
}
