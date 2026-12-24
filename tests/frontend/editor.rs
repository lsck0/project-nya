//! `editor.rs` over a loaded program: what a hover describes, the hints of a range, and the import and the spelling a
//! file needs for a name of another, R-437 to R-439.

use std::path::Path;

use frontend::check::Type;
use frontend::database::SourceFile;
use frontend::editor::{
    HintKinds, HintShown, ImportEdit, Written, declaration_written, describe, hints, import_edit, type_spelled,
};
use frontend::loader::{Loaded, import_text};

use crate::query::program;

const MAIN: &str = "/project/main.nl";
const SHAPES: &str = "/project/inner/shapes.nl";
const MAIN_SOURCE: &str = "scope main;

const zeta := scope \"zeta\";

const measure := fn(scale: u64) -> u64 {
    let size := zeta.size_of(scale);
    return size;
};
";
const ZETA_SOURCE: &str = "scope zeta;

const shapes := scope \"inner/shapes\";

pub const size_of := fn(value: u64) -> u64 {
    return value;
};
";
const SHAPES_SOURCE: &str = "scope shapes;

/// A box.
pub const Box := struct {
    width: u32;
    height: u64;
};

const Hidden := struct {
    width: u32;
};
";

fn loaded(main: &str) -> Loaded {
    program(&[(MAIN, main), ("/project/zeta.nl", ZETA_SOURCE), (SHAPES, SHAPES_SOURCE)])
}

fn file(loaded: &Loaded, path: &str) -> SourceFile {
    loaded.database.file(Path::new(path)).expect("the program holds the file")
}

/// `text` with the edit in it.
fn inserted(text: &str, edit: &ImportEdit) -> String {
    let (before, after) = text.split_at(edit.at as usize);
    format!("{before}{}{after}", edit.text)
}

#[test]
fn an_import_goes_by_path_among_the_others_or_under_the_scope_line() {
    let import = "const shapes := scope \"inner/shapes\";";
    let first = MAIN_SOURCE.replace("const zeta", &format!("{import}\nconst zeta"));
    let last_source = MAIN_SOURCE.replace("const zeta", "const alpha := scope \"zeta\";\nconst zeta");
    let last = last_source.replace("const alpha", &format!("{import}\nconst alpha"));
    let alone_source = "scope main;\n\nconst LIMIT := 7;\n".to_owned();
    let alone = alone_source.replace("scope main;", &format!("scope main;\n\n{import}"));
    for (source, expected) in [(MAIN_SOURCE.to_owned(), first), (last_source, last), (alone_source, alone)] {
        let loaded = loaded(&source);
        let main = file(&loaded, MAIN);
        let edit =
            import_edit(&loaded.database, main, Path::new(SHAPES), "shapes", None).expect("the scope has a path");
        assert_eq!(edit.name, "shapes");
        assert_eq!(inserted(&source, &edit), expected);
    }
}

#[test]
fn an_import_leaves_each_comment_with_what_it_stands_at() {
    let import = "const shapes := scope \"inner/shapes\";";
    for (source, expected) in [
        (
            "scope main; // the program\n\nconst LIMIT := 7;\n",
            format!("scope main; // the program\n\n{import}\n\nconst LIMIT := 7;\n"),
        ),
        (
            "scope main;\n\nconst alpha := scope \"alpha\"; // first\n// second\nconst zeta := scope \"zeta\";\n",
            format!(
                "scope main;\n\nconst alpha := scope \"alpha\"; // first\n{import}\n// second\nconst zeta := scope \
                 \"zeta\";\n"
            ),
        ),
        (
            "scope main; // the program\n// two\n// lines\nconst zeta := scope \"zeta\";\n",
            format!("scope main; // the program\n{import}\n// two\n// lines\nconst zeta := scope \"zeta\";\n"),
        ),
        (
            "scope main;\n\n/// Its text.\nconst LIMIT := 7;\n",
            format!("scope main;\n\n{import}\n\n/// Its text.\nconst LIMIT := 7;\n"),
        ),
        (
            "scope main;\n\nconst alpha := scope \"alpha\";\n// zeta\nconst zeta := scope \"zeta\";\n",
            format!(
                "scope main;\n\nconst alpha := scope \"alpha\";\n{import}\n// zeta\nconst zeta := scope \"zeta\";\n"
            ),
        ),
        (
            "scope main;\n\n// apart\n\nconst zeta := scope \"zeta\";\n",
            format!("scope main;\n\n// apart\n\n{import}\nconst zeta := scope \"zeta\";\n"),
        ),
        (
            "scope main;\r\n\r\nconst alpha := scope \"alpha\"; // first\r\n",
            format!("scope main;\r\n\r\nconst alpha := scope \"alpha\"; // first\r\n{import}\n"),
        ),
    ] {
        let loaded = loaded(source);
        let main = file(&loaded, MAIN);
        let edit =
            import_edit(&loaded.database, main, Path::new(SHAPES), "shapes", None).expect("the scope has a path");
        assert_eq!(inserted(source, &edit), expected);
    }
}

#[test]
fn an_import_takes_the_name_its_scope_states_and_only_one_the_file_can_declare() {
    let named = |main: &str, path: &str, stated: &str| {
        let loaded = loaded(main);
        let main = file(&loaded, MAIN);
        import_edit(&loaded.database, main, Path::new(path), stated, None).map(|edit| (edit.name, edit.text))
    };
    let import = |name: &str, path: &str| Some((name.to_owned(), format!("\n\nconst {name} := scope \"{path}\";")));
    let free = "scope main;\n";
    let taken = "scope main;\n\nconst shapes := 1;\n";
    let file = "/project/my-shapes.nl";
    assert_eq!(named(free, file, "shapes"), import("shapes", "my-shapes"), "the stem is no name");
    assert_eq!(named(free, file, ""), None, "nothing gives a name");
    assert_eq!(named(taken, file, "shapes"), None);
    let inner = "/project/game/my-parts/shapes.nl";
    assert_eq!(named(free, inner, "shapes"), import("shapes", "game/my-parts/shapes"));
    assert_eq!(named(taken, inner, "shapes"), import("game_shapes", "game/my-parts/shapes"), "`my-parts` is no name");
    assert_eq!(named(free, "/project/game/u8.nl", ""), import("game_u8", "game/u8"), "a type of the language");
    assert_eq!(named(free, "/project/game/void.nl", "void"), import("game_void", "game/void"), "a prelude's name");
}

#[test]
fn a_path_is_written_from_the_project_or_std_and_only_where_an_import_reaches_it() {
    let loaded = loaded(MAIN_SOURCE);
    let layout = loaded.database.layout();
    for (path, written) in [
        ("/project/main.nl", Some("main")),
        (SHAPES, Some("inner/shapes")),
        ("/toolchain/std/io.nl", Some("std/io")),
        ("/toolchain/std/console/index.nl", Some("std/console")),
        ("/toolchain/std/index.nl", Some("std")),
        ("/project/inner/index.nl", Some("inner")),
        ("/project/index.nl", Some("index")),
        ("/toolchain/engine/window.nl", Some("engine/window")),
        ("/toolchain/engine/ui/index.nl", Some("engine/ui")),
        ("/project/engine/window.nl", None),
        ("/project/std/io.nl", None),
        ("/project/src/engine/window.nl", Some("src/engine/window")),
        ("/project/.hidden/a.nl", None),
        ("/project/vendor/a.nl", None),
        ("/elsewhere/a.nl", None),
        ("/project/main.txt", None),
    ] {
        assert_eq!(import_text(layout, Path::new(path)).as_deref(), written, "{path}");
    }
}

#[test]
fn a_type_takes_its_import_and_a_private_one_is_not_written() {
    let loaded = loaded(MAIN_SOURCE);
    let database = &loaded.database;
    let (main, shapes) = (file(&loaded, MAIN), file(&loaded, SHAPES));
    let summary = database.file_summary(shapes);
    let [open, hidden] = summary.declarations[..] else { panic!("the file declares two types") };

    let through = type_spelled(database, main, Type::named(database, open));
    assert_eq!((through.text.as_str(), through.writable, through.imports.len()), ("shapes.Box", true, 1));
    let own = type_spelled(database, shapes, Type::named(database, open));
    assert_eq!((own.text.as_str(), own.writable, own.imports.len()), ("Box", true, 0));
    assert!(!type_spelled(database, main, Type::named(database, hidden)).writable);
    assert!(matches!(declaration_written(database, main, hidden), Written::Nowhere));
    let zeta = file(&loaded, "/project/zeta.nl");
    assert!(matches!(declaration_written(database, zeta, open), Written::Here(name) if name == "shapes.Box"));
}

#[test]
fn a_type_is_described_with_its_text_size_and_place() {
    let loaded = loaded(MAIN_SOURCE);
    let shapes = file(&loaded, SHAPES);
    let at = SHAPES_SOURCE.find("Box").expect("it stands") as u32;
    let described = describe(&loaded.database, shapes, at).expect("a name stands there");
    assert!(described.code.starts_with("pub const Box := struct {"), "{}", described.code);
    assert_eq!(described.documentation, "A box.");
    assert_eq!(described.facts, ["size 16, alignment 8", "declared at inner/shapes.nl:4:11"]);
}

#[test]
fn hints_stand_in_their_range_alone() {
    let loaded = loaded(MAIN_SOURCE);
    let main = file(&loaded, MAIN);
    let both = HintKinds { types: true, arguments: true };
    let found = hints(&loaded.database, main, [0, MAIN_SOURCE.len() as u32], both);
    let shown: Vec<String> = found
        .iter()
        .map(|hint| match &hint.shown {
            HintShown::Type { text, .. } => format!(": {text}"),
            HintShown::Argument(parameter) => format!("{parameter}:"),
        })
        .collect();
    assert_eq!(shown, [": u64", "value:"]);
    let before = [0, found[0].at - 1];
    assert!(hints(&loaded.database, main, before, both).is_empty(), "no hint stands before the first");
}
