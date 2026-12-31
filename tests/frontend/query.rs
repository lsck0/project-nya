//! `query.rs` over a loaded program: what stands at a place, where it is declared, every use of it and the names a
//! pattern finds, R-340.

use std::path::{Path, PathBuf};

use frontend::check::{declaration_path, declaration_path_within, type_symbol};
use frontend::database::{SourceFile, supported};
use frontend::loader::{self, Layout, Library, Loaded};
use frontend::query::{
    self, Location, Target, TargetAnswer, definition, references, symbol_find, symbols, target_at, target_symbol,
    type_at,
};
use fuzz::checkout::library_path;
use harness::NotSupported;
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

pub fn program(files: &[(&str, &str)]) -> Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for path in ["core.nl", "io.nl", "meta.nl"].map(library_path) {
        let text = RealFileSystem::new().read(&Path::new("lib").join(&path)).expect("a std file reads");
        platform.files.write(&Path::new("/toolchain").join(&path), &text).expect("the file writes");
    }
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the file writes");
    }
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    loader::load(
        &platform,
        &SimulatedExecutor::new(Seed(0)),
        layout,
        Path::new(files[0].0),
        backend::lower::spirv_compile,
    )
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
    let multiply = "language.core.u64.(_ * _)(u64, u64) -> u64";
    assert_eq!(at("picked * shapes", "*"), expected("u64", "*", Some(multiply)), "an operator is a call");
    assert_eq!(at("+ LIMIT", "LIMIT"), expected("u64", "LIMIT", None), "an untyped constant has its place's type");
    let conversion = at("u64.(box", ".(").expect("a conversion's form is a call");
    assert_eq!((conversion.0.as_str(), conversion.1.as_str()), ("u64", ".("));
    assert!(conversion.2.is_some_and(|chosen| chosen.starts_with("language.core.") && chosen.contains(".(_)")));
    assert_eq!(at("shapes := scope", "shapes"), None, "an import has no type");
    assert_eq!(at("\n\nconst LIMIT", "\n"), None, "nor has space");
}

#[test]
fn definition_is_the_declared_name_in_its_file() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let of = |context: &str, inside: &str| {
        let TargetAnswer { target, .. } =
            target_at(database, file(&loaded, MAIN), offset(MAIN_SOURCE, context, inside))?;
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
    let TargetAnswer { target: operator, .. } =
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
    let TargetAnswer { target: local, .. } =
        target_at(database, file(&loaded, MAIN), offset(MAIN_SOURCE, "let wide", "wide")).expect("wide");
    let found: Vec<u32> = references(database, local).iter().map(|location| location.start).collect();
    assert_eq!(found, [offset(MAIN_SOURCE, "pick(wide)", "wide"), offset(MAIN_SOURCE, "twice(wide)", "wide")]);
    assert_eq!(symbol_find(database, "main.pick"), [], "a function's symbol holds its types, R-025");
}

/// The pattern is the whole name, its scope written or left out, and `*` any run of characters, R-340.
#[test]
fn symbols_match_whole_names_with_or_without_their_scope() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let found = |pattern: &str| -> Vec<String> {
        symbols(database, pattern).iter().map(|&declaration| database.function_symbol(declaration)).collect()
    };
    assert_eq!(found("pick"), ["main.pick(u32) -> u32", "main.pick(u64) -> u64"]);
    assert_eq!(found("Box"), ["shapes.Box"], "a parameter's type is no part of a name");
    let shapes = ["shapes.Box", "shapes.height_of(shapes.Box) -> u64", "shapes.twice(u64) -> u64"];
    assert_eq!(found("shapes.*"), shapes);
    for pattern in ["shapes.twice", "twice", "tw*", "*wice", "t*i*e", "shapes.*ce", "**twice**"] {
        assert_eq!(found(pattern), shapes[2..], "`{pattern}`");
    }
    for pattern in ["", "wice", "twic", "hapes", "shapes.", "t*x", "twice*(", "Box.*", "apes.twice"] {
        assert_eq!(found(pattern), Vec::<String>::new(), "`{pattern}`");
    }
    assert_eq!(found("u8.(_ + _)").len(), 1, "an operator is found by its form");
    assert_eq!(found("nothing_named_so"), Vec::<String>::new());
}

/// The members offered at the end of `written`, which stands in `area` in place of its first statement.
fn members_after(written: &str) -> Vec<(String, String)> {
    let source = MAIN_SOURCE.replace("let wide := u64.(box.width);", written);
    let loaded = program(&[(MAIN, &source), (SHAPES, SHAPES_SOURCE)]);
    let database = &loaded.database;
    let end = source.find(written).expect("it stands") + written.trim_end_matches([')', ';']).len();
    let members = query::members_at(database, file(&loaded, MAIN), end as u32);
    let shown =
        |member: &query::Member| (target_symbol(database, member.target), type_symbol(database, member.written));
    members.iter().map(shown).map(|(symbol, written)| (symbol.expect("a field has a symbol"), written)).collect()
}

#[test]
fn members_are_the_fields_of_the_value_before_the_dot_complete_or_not() {
    let fields = [("shapes.Box.width", "u32"), ("shapes.Box.height", "u64")];
    let fields = fields.map(|(symbol, written)| (symbol.to_owned(), written.to_owned()));
    for written in ["let wide := box.width;", "let wide := box.", "box.", "box.wi", "let wide := u64.(box.);"] {
        assert_eq!(members_after(written), fields, "after `{written}`");
    }
    for written in ["let wide := 1;", "let wide := box.width.", "let wide := box", "let wide := shapes.", "missing."] {
        assert_eq!(members_after(written), [], "after `{written}`");
    }
}

/// `symbols` names an operator of the prelude without its whole signature, by the path the signature gives.
#[test]
fn symbols_name_each_operator_as_its_signature_does() {
    let loaded = shapes_program();
    let database = &loaded.database;
    let mut operators = 0;
    for &file in database.files() {
        let scope = database.scope_path(file);
        for &declaration in &database.file_summary(file).declarations {
            let listed = declaration_path_within(database, &scope, declaration);
            assert_eq!(listed, declaration_path(database, declaration));
            operators += usize::from(listed.ends_with("_)"));
        }
    }
    assert!(operators > 100, "the prelude's operators and conversions are among them: {operators}");
}

/// `main.nl` beside declarations that wait for a later phase: an operator, one whose own type waits, a function with a
/// constant in its body and a struct; and beside a C function that waits for none.
fn waiting_program() -> Loaded {
    let waiting = "const Letter := struct {
    byte: u8;
};

const Letter.(_ + _) := fn(left: Letter, right: char) -> Letter {
    return left;
};

const f16.(_ + _) := fn(left: f16, right: f16) -> f16 {
    return left;
};

const Letter.raised := fn(letter: Letter, by: char) -> Letter {
    const BY := 1;
    return letter;
};

const Glyph := struct {
    letter: char;
};

@c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;
";
    program(&[(MAIN, &format!("{MAIN_SOURCE}\n{waiting}")), (SHAPES, SHAPES_SOURCE)])
}

/// A name asks for no type of a later phase: a declaration that waits for one is listed by the name it is written with,
/// and hides none of the others.
#[test]
fn symbols_name_a_declaration_that_waits_for_a_later_phase_as_it_is_written() {
    let loaded = waiting_program();
    let database = &loaded.database;
    let found = |pattern: &str| -> Vec<String> {
        symbols(database, pattern).iter().map(|&declaration| declaration_path(database, declaration)).collect()
    };
    assert_eq!(
        found("main.Letter*"),
        ["main.Letter", "main.Letter.(_ + _)", "main.Letter.raised", "main.Letter.raised.BY"]
    );
    assert_eq!(found("main.f16.*"), ["main.f16.(_ + _)"]);
    assert_eq!(found("main.pick"), ["main.pick", "main.pick"], "what waits hides no other name");
}

/// An answer gives the symbol of each declaration, and the path of one whose signature waits for a later phase.
#[test]
fn an_answer_holds_what_waits_for_a_later_phase_beside_the_symbols_of_the_others() {
    let loaded = waiting_program();
    let database = &loaded.database;
    let listed = |pattern: &str| -> Vec<String> {
        let answer = query::symbols_answer(database, pattern).value;
        let symbols = answer["symbols"].as_array().expect("a list").iter();
        symbols.map(|found| found["symbol"].as_str().expect("a symbol").to_owned()).collect()
    };
    let letters = ["main.Letter", "main.Letter.(_ + _)", "main.Letter.raised", "main.Letter.raised.BY"];
    assert_eq!(listed("main.Letter*"), letters);
    assert_eq!(listed("main.pick"), ["main.pick(u32) -> u32", "main.pick(u64) -> u64"]);
    for symbol in
        ["main.Letter", "main.Letter.byte", "main.Letter.raised", "abs", "language.core.u8.(_ + _)(u8, u8) -> u8"]
    {
        assert_eq!(symbol_find(database, symbol).len(), 1, "`{symbol}` is found beside what waits");
    }
}

/// A symbol that nothing has may be that of a declaration that waits, which is reported and not left out.
#[test]
fn a_symbol_that_only_a_waiting_declaration_may_have_is_reported() {
    let loaded = waiting_program();
    let database = &loaded.database;
    assert_eq!(supported(|| symbol_find(database, "main.Glyph.letter")), Err(NotSupported("P3")));
    assert_eq!(symbol_find(database, "main.nothing"), [], "no waiting declaration has a name like it");
    assert_eq!(symbol_find(database, "missing"), [], "no waiting declaration imports it");
    let other =
        "scope other;\n\n@c_import(.{ library = \"c\", symbol = \"abs\" }) const c_abs: fn(value: char) -> s32;\n";
    let main = "scope main;\n\nconst other := scope \"other\";\n\n\
        @c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n";
    let loaded = program(&[(MAIN, main), ("/project/other.nl", other)]);
    let imports = supported(|| symbol_find(&loaded.database, "abs"));
    assert_eq!(imports, Err(NotSupported("P3")), "one of two imports of a C function waits");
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
    let TargetAnswer { target, .. } =
        target_at(database, main, offset(source, "return size", "size")).expect("a use of the parameter");
    let declared = definition(database, target).expect("the parameter is declared");
    assert_eq!(declared.start, offset(source, ", size: u64", "size"), "the function's own parameter");
}

/// A generic function's name has the result type of the instance a call chooses, and where it is declared that of the
/// declaration, its compile time parameter written by its name.
#[test]
fn the_name_of_a_generic_function_has_a_type_without_numbered_parameters() {
    let source = "scope main;\n\nconst same := fn(value: $T) -> T {\n    return value;\n};\n\n\
                  const twice := fn(count: u32) -> u32 {\n    return same(count);\n};\n";
    let loaded = program(&[(MAIN, source)]);
    let (database, main) = (&loaded.database, file(&loaded, MAIN));
    let answer = |context| query::type_answer(database, main, offset(source, context, "same")).value;
    let (called, declared) = (answer("same(count)"), answer("same := fn"));
    assert_eq!((called["type"].as_str(), called["overload"].is_string()), (Some("u32"), true), "{called}");
    assert_eq!(declared["type"], "$T", "{declared}");
}

/// A program of one main file and the scope `other` that checks clean.
fn checked_program(main: &str, other: &str) -> Loaded {
    let loaded = program(&[(MAIN, main), ("/project/other.nl", other)]);
    for &file in loaded.database.files() {
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(diagnostics.is_empty(), "the program checks: {diagnostics:?}");
    }
    loaded
}

/// Where main uses what `symbol` names, by offset.
fn uses_in_main(loaded: &Loaded, symbol: &str) -> Vec<u32> {
    let database = &loaded.database;
    let targets = symbol_find(database, symbol);
    assert_eq!(targets.len(), 1, "`{symbol}` is one thing: {targets:?}");
    assert_eq!(target_symbol(database, targets[0]).as_deref(), Some(symbol));
    let main = file(loaded, MAIN);
    references(database, targets[0]).iter().filter(|found| found.file == main).map(|found| found.start).collect()
}

/// The symbol of what the name at a place of main means.
fn meant(loaded: &Loaded, source: &str, context: &str, inside: &str) -> Option<String> {
    let TargetAnswer { target, .. } = target_at(&loaded.database, file(loaded, MAIN), offset(source, context, inside))?;
    target_symbol(&loaded.database, target)
}

#[test]
fn a_body_s_declarations_answer_as_a_file_s_do() {
    let source = "scope main;

const helper := fn(x: u32) -> u32 { return x; };
const outer := fn(x: u32) -> u32 {
    const LIMIT := 7;
    const inner := fn(y: u32) -> u32 {
        const deep := fn(z: u32) -> u32 { return helper(z); };
        return deep(y) + LIMIT;
    };
    return helper(inner(x));
};
";
    let loaded = checked_program(source, "scope other;\n");
    let database = &loaded.database;
    let main = file(&loaded, MAIN);
    let at = |context: &str, inside: &str| offset(source, context, inside);
    assert_eq!(
        uses_in_main(&loaded, "main.helper(u32) -> u32"),
        [at("helper(z)", "helper"), at("helper(inner", "helper")]
    );
    let inner = "main.outer(u32) -> u32.inner(u32) -> u32";
    assert_eq!(uses_in_main(&loaded, inner), [at("inner(x)", "inner")]);
    assert_eq!(uses_in_main(&loaded, "main.outer(u32) -> u32.LIMIT"), [at("+ LIMIT", "LIMIT")]);
    assert_eq!(meant(&loaded, source, "inner := fn", "inner").as_deref(), Some(inner));
    assert_eq!(meant(&loaded, source, "LIMIT := 7", "LIMIT").as_deref(), Some("main.outer(u32) -> u32.LIMIT"));
    let deep = symbols(database, "deep");
    assert_eq!(deep.len(), 1, "a pattern finds a body's function: {deep:?}");
    assert_eq!(meant(&loaded, source, "deep(y)", "deep"), Some(database.function_symbol(deep[0])));
    let typed =
        type_at(database, main, at("helper(z)", "z")).expect("a parameter of the innermost function has a type");
    assert_eq!((type_symbol(database, typed.written), typed.location.start), ("u32".into(), at("helper(z)", "z")));
    let TargetAnswer { target: after, .. } =
        target_at(database, main, at("(inner(x))", "x")).expect("a use past the inner functions");
    assert_eq!(definition(database, after).map(|found| found.start), Some(at("outer := fn(x", "x")));
}

/// A constant that an array's count names is used there, alone or within an operator, and so is its scope.
#[test]
fn a_constant_that_a_count_names_is_used_there() {
    let main = "scope main;\n\nconst other := scope \"other\";\n\nconst OWN := 2;\n\nconst Held := struct {\n    \
                first: u8[OWN];\n    second: u8[OWN * 2];\n    third: u8[other.FAR];\n    \
                fourth: u8[other.FAR + 1];\n};\n";
    let loaded = checked_program(main, "scope other;\n\npub const FAR := 4;\n");
    let at = |context: &str, inside: &str| offset(main, context, inside);
    assert_eq!(uses_in_main(&loaded, "main.OWN"), [at("[OWN]", "OWN"), at("[OWN * 2]", "OWN")]);
    assert_eq!(uses_in_main(&loaded, "other.FAR"), [at("[other.FAR]", "FAR"), at("[other.FAR + 1]", "FAR")]);
    assert_eq!(uses_in_main(&loaded, "main.other"), [at("[other.FAR]", "other"), at("[other.FAR + 1]", "other")]);
}

#[test]
fn an_alias_is_a_use_of_what_it_names_and_so_is_each_use_of_it() {
    let source = "scope main;

const other := scope \"other\";
const Pair := struct { v: u32; };
const Q := Pair;
const Q.doubled := fn(q: Q) -> u32 { return q.v; };
const LIMIT := 7;
const BOUND: u32 = LIMIT;
const helper := fn(x: u32) -> u32 { return x; };
const again := helper;
const far := other.size;
const f := fn(p: Q) -> u32 {
    const near := again;
    let made := Q.{ v = near(p.v) };
    return again(made.v) + far() + Q.doubled(p);
};
";
    let loaded = checked_program(source, "scope other;\npub const size := fn() -> u32 { return 3; };\n");
    let at = |context: &str, inside: &str| offset(source, context, inside);
    let of_alias = [
        at("const Q.doubled", "Q"),
        at("fn(q: Q)", "Q)"),
        at("fn(p: Q)", "Q)"),
        at("Q.{", "Q"),
        at("+ Q.doubled", "Q"),
    ];
    assert_eq!(uses_in_main(&loaded, "main.Q"), of_alias);
    let of_type: Vec<u32> = [at(":= Pair;", "Pair")].into_iter().chain(of_alias).collect();
    assert_eq!(uses_in_main(&loaded, "main.Pair"), of_type);
    assert_eq!(
        uses_in_main(&loaded, "main.Pair.v"),
        [at("q.v", "v"), at("{ v = near", "v"), at("p.v", "v"), at("made.v", "v")]
    );
    assert_eq!(uses_in_main(&loaded, "main.Pair.doubled(main.Pair) -> u32"), [at("+ Q.doubled", "doubled")]);
    let of_helper =
        [at(":= helper", "helper"), at(":= again", "again"), at("near(p", "near"), at("again(made", "again")];
    assert_eq!(uses_in_main(&loaded, "main.helper(u32) -> u32"), of_helper);
    assert_eq!(uses_in_main(&loaded, "main.again"), [at(":= again", "again"), at("again(made", "again")]);
    assert_eq!(uses_in_main(&loaded, "main.LIMIT"), [at("= LIMIT", "LIMIT")]);
    assert_eq!(uses_in_main(&loaded, "other.size() -> u32"), [at("other.size", "size"), at("far()", "far")]);
    assert_eq!(uses_in_main(&loaded, "main.other"), [at("other.size", "other")]);
    assert_eq!(meant(&loaded, source, "fn(p: Q)", "Q)").as_deref(), Some("main.Pair"), "a use means what is named");
    assert_eq!(meant(&loaded, source, "const Q := Pair", "Q").as_deref(), Some("main.Q"));
}

#[test]
fn a_scope_pattern_s_names_are_told_apart() {
    let source = "scope main;

const .{ size as s, wide } := scope \"other\";
const f := fn() -> u32 { return s() + wide(); };
";
    let other = "scope other;
pub const size := fn() -> u32 { return 3; };
pub const wide := fn() -> u32 { return 4; };
";
    let loaded = checked_program(source, other);
    let at = |context: &str, inside: &str| offset(source, context, inside);
    assert_eq!(uses_in_main(&loaded, "other.size() -> u32"), [at("size as", "size"), at("s()", "s")]);
    assert_eq!(uses_in_main(&loaded, "other.wide() -> u32"), [at("wide }", "wide"), at("wide()", "wide")]);
    assert_eq!(uses_in_main(&loaded, "main.s"), [at("s()", "s")]);
    assert_eq!(uses_in_main(&loaded, "main.wide"), [at("wide()", "wide")]);
    assert_eq!(uses_in_main(&loaded, "other"), [at("\"other\"", "\"")], "the pattern's import is a use of the scope");
    assert_eq!(meant(&loaded, source, "as s,", "s,").as_deref(), Some("main.s"));
    assert_eq!(meant(&loaded, source, "size as", "size").as_deref(), Some("other.size() -> u32"));
    assert_eq!(meant(&loaded, source, "wide }", "wide").as_deref(), Some("other.wide() -> u32"));
    assert_eq!(meant(&loaded, source, "\"other\"", "\"").as_deref(), Some("other"));
}

/// A macro that runs code is not supported yet, R-255, which a question that reaches it reports: an answer without the
/// uses in its body would be silently short, R-340.
#[test]
fn a_macro_that_runs_code_is_reported_and_not_left_out() {
    let main = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst helper := fn(count: u32) -> u32 {\n    return \
                count;\n};\n\nconst later := fn() -> meta.Code {\n    let count := helper(2);\n    let code := quote { 1 \
                };\n    return code;\n};\n";
    let loaded = program(&[(MAIN, main)]);
    let database = &loaded.database;
    let [helper] = symbol_find(database, "main.helper(u32) -> u32")[..] else { panic!("one helper") };
    assert_eq!(supported(|| references(database, helper)), Err(NotSupported("P5")));
    let place = offset(main, "helper(2)", "helper");
    assert!(supported(|| target_at(database, file(&loaded, MAIN), place)).is_err(), "a place in its body");
}
