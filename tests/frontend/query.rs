//! `query.rs` over a loaded program: what stands at a place, where it is declared, every use of it and the names a
//! pattern finds, R-340.

use std::path::{Path, PathBuf};

use frontend::check::type_symbol;
use frontend::database::SourceFile;
use frontend::loader::{self, Layout, Loaded};
use frontend::query::{
    self, Location, Target, definition, references, symbol_find, symbols, target_at, target_symbol, type_at,
};
use harness::jobs::SimulatedExecutor;
use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed};

const MAIN: &str = "/project/main.nl";
const SHAPES: &str = "/project/shapes.nl";

const MAIN_SOURCE: &str = "scope main;

const shapes := scope \"shapes\";

const LIMIT := 7;

const pick := fn(value: u32) -> u32 {
    return value;
};

const pick := fn(value: u64) -> u64 {
    return value;
};

const area := fn(box: shapes.Box) -> u64 {
    let wide := u64.(box.width);
    let picked := pick(wide);
    let scaled := picked * shapes.twice(wide);
    return scaled + LIMIT;
};
";

const SHAPES_SOURCE: &str = "scope shapes;

pub const Box := struct {
    width: u32;
    height: u64;
};

pub const height_of := fn(box: Box) -> u64 {
    return box.height;
};

pub const twice := fn(value: u64) -> u64 {
    return value + value;
};
";

fn program(files: &[(&str, &str)]) -> Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for name in ["core", "io", "meta"] {
        let text = RealFileSystem::new().read(Path::new(&format!("std/{name}.nl"))).expect("a std file reads");
        platform.files.write(Path::new(&format!("/toolchain/std/{name}.nl")), &text).expect("the file writes");
    }
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the file writes");
    }
    let layout = Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") };
    loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(files[0].0))
}

fn shapes_program() -> Loaded {
    let loaded = program(&[(MAIN, MAIN_SOURCE), (SHAPES, SHAPES_SOURCE)]);
    for &file in loaded.database.files() {
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(diagnostics.is_empty(), "the program checks: {diagnostics:?}");
    }
    loaded
}

/// The offset of `inside` in the one place of `context` in `source`.
fn offset(source: &str, context: &str, inside: &str) -> u32 {
    assert_eq!(source.matches(context).count(), 1, "`{context}` stands once");
    (source.find(context).expect("it stands") + context.find(inside).expect("it is inside")) as u32
}

fn file(loaded: &Loaded, path: &str) -> SourceFile {
    loaded.database.file(Path::new(path)).expect("the file is loaded")
}

fn text(loaded: &Loaded, location: Location) -> String {
    let bytes = loaded.database.text(location.file).bytes();
    String::from_utf8_lossy(&bytes[location.start as usize..location.end as usize]).into_owned()
}

/// The type at a place of main, the text it is of and the function chosen there.
fn type_of(loaded: &Loaded, context: &str, inside: &str) -> Option<(String, String, Option<String>)> {
    let database = &loaded.database;
    let found = type_at(database, file(loaded, MAIN), offset(MAIN_SOURCE, context, inside))?;
    let overload = found.overload.map(|declaration| database.function_symbol(declaration));
    Some((type_symbol(database, found.written), text(loaded, found.location), overload))
}

#[test]
fn type_names_what_stands_at_a_place_and_the_overload_chosen() {
    let loaded = shapes_program();
    let expected = |written: &str, of: &str, overload: Option<&str>| {
        Some((written.to_owned(), of.to_owned(), overload.map(str::to_owned)))
    };
    let at = |context, inside| type_of(&loaded, context, inside);
    assert_eq!(at("let wide", "wide"), expected("u64", "wide", None), "a `let`'s name");
    assert_eq!(at("fn(box: shapes", "box"), expected("shapes.Box", "box", None), "a parameter's name");
    assert_eq!(at("shapes.Box", "Box"), expected("shapes.Box", "shapes.Box", None), "a type");
    assert_eq!(at("box.width", "width"), expected("u32", "box.width", None), "a field gives its place's type");
    assert_eq!(at("picked * shapes", "picked"), expected("u64", "picked", None), "a local's use");
    assert_eq!(
        at("pick(wide)", "pick"),
        expected("u64", "pick", Some("main.pick(u64) -> u64")),
        "a call's name gives the overload chosen and its result"
    );
    let declared = Some("main.pick(u64) -> u64");
    assert_eq!(at("pick := fn(value: u64)", "pick"), expected("u64", "pick", declared), "a function's own name");
    let multiply = "std.core.u64.(_ * _)(u64, u64) -> u64";
    assert_eq!(at("picked * shapes", "*"), expected("u64", "*", Some(multiply)), "an operator is a call");
    assert_eq!(at("+ LIMIT", "LIMIT"), expected("u64", "LIMIT", None), "an untyped constant has its place's type");
    let conversion = at("u64.(box", ".(").expect("a conversion's form is a call");
    assert_eq!((conversion.0.as_str(), conversion.1.as_str()), ("u64", ".("));
    assert!(conversion.2.is_some_and(|chosen| chosen.starts_with("std.core.") && chosen.contains(".(_)")));
    assert_eq!(at("shapes := scope", "shapes"), None, "an import has no type");
    assert_eq!(at("\n\nconst LIMIT", "\n"), None, "nor has space");
}

#[test]
fn definition_is_the_declared_name_in_its_file() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let of = |context: &str, inside: &str| {
        let (target, _) = target_at(database, file(&loaded, MAIN), offset(MAIN_SOURCE, context, inside))?;
        let location = definition(database, target)?;
        Some((database.path(location.file).to_path_buf(), location.start))
    };
    let main = |context: &str, inside: &str| Some((PathBuf::from(MAIN), offset(MAIN_SOURCE, context, inside)));
    let shapes = |context: &str, inside: &str| Some((PathBuf::from(SHAPES), offset(SHAPES_SOURCE, context, inside)));
    assert_eq!(of("pick(wide)", "pick"), main("pick := fn(value: u64)", "pick"), "the overload chosen, not the first");
    assert_eq!(of("pick(wide)", "wide"), main("let wide", "wide"));
    assert_eq!(of("(box.width)", "box"), main("fn(box: shapes", "box"));
    assert_eq!(of("box.width", "width"), shapes("width: u32", "width"));
    assert_eq!(of("shapes.Box", "Box"), shapes("Box := struct", "Box"));
    assert_eq!(of("shapes.Box", "shapes"), main("shapes := scope", "shapes"), "an import's name is its declaration");
    assert_eq!(of("scope \"shapes\"", "\"shapes"), Some((PathBuf::from(SHAPES), 0)), "an import's path is the file");
    assert_eq!(of("shapes.twice", "twice"), shapes("twice := fn", "twice"));
    assert_eq!(of("+ LIMIT", "LIMIT"), main("LIMIT := 7", "LIMIT"));
    let (operator, _) =
        target_at(database, file(&loaded, MAIN), offset(MAIN_SOURCE, "picked * shapes", "*")).expect("an operator");
    let location = definition(database, operator).expect("the operator is declared");
    assert_eq!(text(&loaded, location), "u64.(_ * _)", "an operator's name is its whole form");
    assert_eq!(of("return scaled", "return"), None, "a keyword is no name");
}

#[test]
fn references_are_the_uses_of_the_one_declaration() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let uses = |symbol: &str| -> Vec<(PathBuf, u32)> {
        let targets = symbol_find(database, symbol);
        assert_eq!(targets.len(), 1, "`{symbol}` is one thing: {targets:?}");
        assert_eq!(target_symbol(database, targets[0]).as_deref(), Some(symbol));
        let found = references(database, targets[0]);
        found.iter().map(|location| (database.path(location.file).to_path_buf(), location.start)).collect()
    };
    let main = |context: &str, inside: &str| (PathBuf::from(MAIN), offset(MAIN_SOURCE, context, inside));
    let shapes = |context: &str, inside: &str| (PathBuf::from(SHAPES), offset(SHAPES_SOURCE, context, inside));
    assert_eq!(uses("main.pick(u64) -> u64"), [main("pick(wide)", "pick")]);
    assert_eq!(uses("main.pick(u32) -> u32"), [], "the overload no call chose has no use");
    assert_eq!(uses("main.LIMIT"), [main("+ LIMIT", "LIMIT")]);
    assert_eq!(uses("shapes.Box"), [main("shapes.Box", "Box"), shapes("box: Box)", "Box")]);
    assert_eq!(uses("shapes.Box.height"), [shapes("box.height", "height")]);
    assert_eq!(uses("main.shapes"), [main("fn(box: shapes", "shapes"), main("* shapes.twice", "shapes")]);
    assert_eq!(uses("shapes"), [main("scope \"shapes\"", "\"shapes")], "a scope is used by its imports");
    let (local, _) = target_at(database, file(&loaded, MAIN), offset(MAIN_SOURCE, "let wide", "wide")).expect("wide");
    let found: Vec<u32> = references(database, local).iter().map(|location| location.start).collect();
    assert_eq!(found, [offset(MAIN_SOURCE, "pick(wide)", "wide"), offset(MAIN_SOURCE, "twice(wide)", "wide")]);
    assert_eq!(symbol_find(database, "main.pick"), [], "a function's symbol holds its types, R-025");
}

#[test]
fn symbols_match_scope_paths_and_names_alone() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let found = |pattern: &str| -> Vec<String> {
        symbols(database, pattern).iter().map(|&declaration| database.function_symbol(declaration)).collect()
    };
    assert_eq!(found("pick"), ["main.pick(u32) -> u32", "main.pick(u64) -> u64"]);
    assert_eq!(found("Box"), ["shapes.Box"], "a parameter's type is no part of a name");
    assert_eq!(found("shapes."), ["shapes.Box", "shapes.height_of(shapes.Box) -> u64", "shapes.twice(u64) -> u64"]);
    assert_eq!(found("u8.(_ + _)").len(), 1, "an operator is found by its form");
    assert_eq!(found("nothing_named_so"), Vec::<String>::new());
}

/// A file that does not parse answers nothing and names why; the others answer still.
#[test]
fn a_broken_file_has_no_answer_and_keeps_the_others() {
    let broken = MAIN_SOURCE.replace("return value;\n};\n\nconst area", "return (;\n};\n\nconst area");
    let loaded = program(&[(MAIN, &broken), (SHAPES, SHAPES_SOURCE)]);
    let database = &loaded.database;
    let main = file(&loaded, MAIN);
    assert!(!query::unanswered(database, main).is_empty());
    assert!(query::unanswered(database, file(&loaded, SHAPES)).is_empty());
    assert_eq!(target_at(database, main, broken.find("wide").expect("it stands") as u32), None);
    assert_eq!(symbol_find(database, "main.LIMIT"), []);
    let [Target::Declaration(shape)] = symbol_find(database, "shapes.Box")[..] else { panic!("one type `Box`") };
    let uses = references(database, Target::Declaration(shape));
    assert_eq!(uses.len(), 1, "the use in the file that parses: {uses:?}");
}

#[test]
fn a_parameter_of_a_function_type_has_a_type_and_is_no_local() {
    let source =
        "scope main;\n\nconst apply := fn(step: fn(size: u32) -> u64, size: u64) -> u64 {\n    return size;\n};\n";
    let loaded = program(&[(MAIN, source)]);
    let (database, main) = (&loaded.database, file(&loaded, MAIN));
    let named = offset(source, "fn(size: u32)", "size");
    let found = type_at(database, main, named).expect("the name has its parameter's type");
    assert_eq!((type_symbol(database, found.written), text(&loaded, found.location)), ("u32".into(), "size".into()));
    assert_eq!(target_at(database, main, named), None, "nothing can use the name");
    let (target, _) = target_at(database, main, offset(source, "return size", "size")).expect("a use of the parameter");
    let declared = definition(database, target).expect("the parameter is declared");
    assert_eq!(declared.start, offset(source, ", size: u64", "size"), "the function's own parameter");
}
