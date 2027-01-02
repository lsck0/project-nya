//! `rename.rs` over a loaded program: the files as a rename leaves them, and each reason it is refused for, R-005.

use std::collections::BTreeMap;
use std::path::Path;

use frontend::loader::Loaded;
use frontend::rename::{Replacement, name_renamable, rename_replacements};

use crate::query::program;

const MAIN: &str = "/project/main.nl";
const SHAPES: &str = "/project/shapes.nl";
const MAIN_SOURCE: &str = "scope main;

const shapes := scope \"shapes\";
const .{ twice, half as halved } := scope \"shapes\";

const Pair := shapes.Box;

const area := fn(box: Pair) -> u64 {
    let wide := twice(box.width);
    let tall := halved(shapes.half(box.height));
    return wide * tall;
};

const made := fn(width: u64) -> Pair {
    let height := width;
    return .{ width, height };
};
";
const SHAPES_SOURCE: &str = "scope shapes;

pub const Box := struct {
    width: u64;
    height: u64;
};

pub const twice := fn(value: u64) -> u64 {
    return value + value;
};

pub const half := fn(value: u64) -> u64 {
    return value / 2;
};
";

/// A place of a file: the bytes where `inside` stands in the one `context`.
struct Place<'place> {
    path: &'place str,
    context: &'place str,
    inside: &'place str,
}

fn in_main<'place>(context: &'place str, inside: &'place str) -> Place<'place> {
    Place { path: MAIN, context, inside }
}

fn in_shapes<'place>(context: &'place str, inside: &'place str) -> Place<'place> {
    Place { path: SHAPES, context, inside }
}

fn shapes_program() -> Loaded {
    checked(MAIN_SOURCE, SHAPES_SOURCE)
}

/// The program of the two files, which checks.
fn checked(main: &str, shapes: &str) -> Loaded {
    let loaded = program(&[(MAIN, main), (SHAPES, shapes)]);
    for &file in loaded.database.files() {
        let unread = loaded.database.file_diagnostics(file);
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(unread.is_empty(), "it is read: {unread:?}\n{main}\n{shapes}");
        assert!(diagnostics.is_empty(), "it checks: {diagnostics:?}\n{main}\n{shapes}");
    }
    loaded
}

fn offset(loaded: &Loaded, place: &Place) -> u32 {
    let file = loaded.database.file(Path::new(place.path)).expect("the program holds the file");
    let source = str::from_utf8(loaded.database.text(file).bytes()).expect("the file is UTF-8");
    assert_eq!(source.matches(place.context).count(), 1, "`{}` stands once", place.context);
    let context = source.find(place.context).expect("it stands");
    let inside = place.context.find(place.inside).expect("it is inside");
    u32::try_from(context + inside).expect("the file is small")
}

fn rename(loaded: &Loaded, place: &Place, new_name: &str) -> Result<Option<Vec<Replacement>>, String> {
    let file = loaded.database.file(Path::new(place.path)).expect("the program holds the file");
    let Some(renamed) = name_renamable(&loaded.database, file, offset(loaded, place))? else { return Ok(None) };
    rename_replacements(&loaded.database, &renamed, new_name).map(Some)
}

/// Main and shapes after the rename, which check as they did before.
fn renamed(place: &Place, new_name: &str) -> [String; 2] {
    renamed_of([MAIN_SOURCE, SHAPES_SOURCE], place, new_name)
}

/// `renamed` over a program of its own.
fn renamed_of(sources: [&str; 2], place: &Place, new_name: &str) -> [String; 2] {
    let loaded = checked(sources[0], sources[1]);
    let mut replacements = rename(&loaded, place, new_name).expect("the rename is not refused").expect("a name stands");
    replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.location.start));
    let mut texts: BTreeMap<&str, String> =
        [(MAIN, sources[0].to_owned()), (SHAPES, sources[1].to_owned())].into_iter().collect();
    for Replacement { location, text } in replacements {
        let path = loaded.database.path(location.file).to_str().expect("the path is UTF-8");
        let source = texts.get_mut(path).expect("only the project's files change");
        source.replace_range(location.start as usize..location.end as usize, &text);
    }
    let texts = [texts[MAIN].clone(), texts[SHAPES].clone()];
    checked(&texts[0], &texts[1]);
    texts
}

fn refusal(loaded: &Loaded, place: &Place, new_name: &str) -> String {
    rename(loaded, place, new_name).expect_err("the rename is refused")
}

#[test]
fn a_function_is_renamed_where_a_scope_pattern_brings_it_and_behind_a_dot() {
    let [main, shapes] = renamed(&in_main("twice(box", "twice"), "doubled");
    assert_eq!(main, MAIN_SOURCE.replace("twice", "doubled"));
    assert_eq!(shapes, SHAPES_SOURCE.replace("twice", "doubled"));
}

#[test]
fn an_alias_keeps_its_name_when_what_it_names_is_renamed() {
    let [main, shapes] = renamed(&in_shapes("half :=", "half"), "halve");
    let expected = MAIN_SOURCE.replace("{ twice, half as", "{ twice, halve as").replace("shapes.half", "shapes.halve");
    assert_eq!(main, expected, "`halved` stays");
    assert_eq!(shapes, SHAPES_SOURCE.replace("half", "halve"));

    let [main, shapes] = renamed(&in_shapes("Box := struct", "Box"), "Crate");
    assert_eq!(main, MAIN_SOURCE.replace("shapes.Box", "shapes.Crate"), "`Pair` stays");
    assert_eq!(shapes, SHAPES_SOURCE.replace("Box", "Crate"));
}

#[test]
fn a_short_field_is_written_in_full_so_that_the_other_name_stays() {
    let [main, shapes] = renamed(&in_shapes("width: u64", "width"), "breadth");
    assert_eq!(main, MAIN_SOURCE.replace("box.width", "box.breadth").replace("{ width,", "{ breadth = width,"));
    assert_eq!(shapes, SHAPES_SOURCE.replace("width", "breadth"));

    let [main, shapes] = renamed(&in_main("let height", "height"), "level");
    assert_eq!(main, MAIN_SOURCE.replace("let height", "let level").replace(", height }", ", height = level }"));
    assert_eq!(shapes, SHAPES_SOURCE);
}

#[test]
fn a_parameter_is_renamed_in_its_function_alone() {
    let [main, shapes] = renamed(&in_shapes("twice := fn(value", "value"), "number");
    assert_eq!(main, MAIN_SOURCE);
    let twice = "twice := fn(value: u64) -> u64 {\n    return value + value;";
    assert_eq!(shapes, SHAPES_SOURCE.replace(twice, &twice.replace("value", "number")));
}

#[test]
fn the_same_name_changes_nothing_and_no_name_answers_nothing() {
    let loaded = shapes_program();
    assert_eq!(rename(&loaded, &in_main("twice(box", "twice"), "twice"), Ok(Some(Vec::new())));
    assert_eq!(rename(&loaded, &in_main("scope main", "scope"), "start"), Ok(None));
}

#[test]
fn a_new_name_that_is_none_or_is_taken_is_refused() {
    let loaded = shapes_program();
    let function = in_shapes("half :=", "half");
    for new_name in ["", "2nd", "two words", "a-b", "return", "(_ + _)"] {
        assert_eq!(refusal(&loaded, &function, new_name), format!("`{new_name}` is not a name"));
    }
    assert_eq!(refusal(&loaded, &function, "Option"), "`Option` is declared in `language/core`, which every file sees");
    let written = |place: &Place, new_name: &str, at: &str| {
        assert_eq!(refusal(&loaded, place, new_name), written_reason(new_name, at));
    };
    written(&function, "twice", "shapes.nl:8:11");
    written(&in_shapes("width: u64", "width"), "height", "shapes.nl:5:5");
    written(&in_main("let wide", "wide"), "tall", "main.nl:10:9");
    written(&in_main("let wide", "wide"), "shapes", "main.nl:10:24");
    written(&in_shapes("twice :=", "twice"), "area", "main.nl:8:7");
    let behind_a_dot = in_shapes("Box := struct", "Box");
    assert!(rename(&loaded, &behind_a_dot, "area").is_ok(), "`shapes.area` is not main's `area`");
}

fn written_reason(new_name: &str, at: &str) -> String {
    format!("`{new_name}` is written at {at} already, and one of the two could come to mean the other")
}

#[test]
fn a_type_name_of_the_language_is_taken_by_a_field_alone() {
    let loaded = shapes_program();
    for new_name in ["u32", "f32", "u8", "f32x4"] {
        let reason = format!("`{new_name}` is one of the language's own types");
        assert_eq!(refusal(&loaded, &in_shapes("twice :=", "twice"), new_name), reason);
        assert_eq!(refusal(&loaded, &in_main("let wide", "wide"), new_name), reason);
    }
    renamed(&in_shapes("width: u64", "width"), "u8");
}

#[test]
fn a_function_whose_overloads_come_by_one_name_is_not_renamed_alone() {
    let shapes = "scope shapes;

pub const area := fn(side: u32) -> u32 {
    return side * side;
};

pub const area := fn(side: u64) -> u64 {
    return side * side;
};
";
    let by_pattern = "scope main;

const .{ area } := scope \"shapes\";

const both := fn(narrow: u32, wide: u64) -> u64 {
    let small := area(narrow);
    return area(wide);
};
";
    let place = in_shapes("area := fn(side: u32", "area");
    let reason = |at: &str| format!("`area` at {at} names every overload of it, and only one would be renamed");
    assert_eq!(refusal(&checked(by_pattern, shapes), &place, "surface"), reason("main.nl:3:10"));

    let by_alias =
        by_pattern.replace(".{ area } := scope \"shapes\"", "surface := shapes.area").replace("area(", "surface(");
    let by_alias = by_alias.replace("scope main;\n", "scope main;\n\nconst shapes := scope \"shapes\";");
    assert_eq!(refusal(&checked(&by_alias, shapes), &place, "extent"), reason("main.nl:4:25"));

    let behind_a_dot = "scope main;

const shapes := scope \"shapes\";

const both := fn(narrow: u32, wide: u64) -> u64 {
    let small := shapes.area(narrow);
    return shapes.area(wide);
};
";
    let [main, shapes_after] = renamed_of([behind_a_dot, shapes], &place, "extent");
    assert_eq!(main, behind_a_dot.replace("area(narrow)", "extent(narrow)"), "the other overload stays");
    assert_eq!(shapes_after, shapes.replacen("area", "extent", 1));
}

/// `twice` under an alias of its name and `half` under one of another, each used.
const ALIASES: &str = "scope main;

const shapes := scope \"shapes\";
const twice := shapes.twice;
const halved := shapes.half;

const area := fn(box: shapes.Box) -> u64 {
    return twice(box.width) + halved(box.height) + shapes.twice(1);
};
";

#[test]
fn an_alias_of_the_same_name_stays_with_its_uses() {
    let [main, shapes] = renamed_of([ALIASES, SHAPES_SOURCE], &in_shapes("twice :=", "twice"), "doubled");
    assert_eq!(main, ALIASES.replace("shapes.twice", "shapes.doubled"));
    assert_eq!(shapes, SHAPES_SOURCE.replace("twice", "doubled"));
}

#[test]
fn a_rename_started_at_a_use_of_an_alias_renames_the_alias() {
    for place in [in_main("halved(box", "halved"), in_main("halved :=", "halved")] {
        let [main, shapes] = renamed_of([ALIASES, SHAPES_SOURCE], &place, "halve");
        assert_eq!(main, ALIASES.replace("halved", "halve"));
        assert_eq!(shapes, SHAPES_SOURCE);
    }
    let [main, shapes] = renamed_of([ALIASES, SHAPES_SOURCE], &in_main("twice(box", "twice"), "doubled");
    let expected = ALIASES.replace("const twice", "const doubled").replace("return twice", "return doubled");
    assert_eq!(main, expected, "the alias of the same name");
    assert_eq!(shapes, SHAPES_SOURCE);
    let [main, _] = renamed(&in_main("halved(shapes", "halved"), "halve");
    assert_eq!(main, MAIN_SOURCE.replace("halved", "halve"), "a name `as` gives");
}

#[test]
fn a_field_does_not_take_the_name_of_a_function_attached_to_its_type() {
    let shapes = format!("{SHAPES_SOURCE}\npub const Box.area := fn(self: Box) -> u64 {{\n    return 1;\n}};\n");
    let loaded = checked(MAIN_SOURCE, &shapes);
    let refused = refusal(&loaded, &in_shapes("height: u64", "height"), "area");
    assert_eq!(refused, written_reason("area", "shapes.nl:16:11"));

    let main = format!("{MAIN_SOURCE}\nconst Pair.surface := fn(self: Pair) -> u64 {{\n    return 1;\n}};\n");
    let loaded = checked(&main, SHAPES_SOURCE);
    let refused = refusal(&loaded, &in_shapes("height: u64", "height"), "surface");
    assert_eq!(refused, written_reason("surface", "main.nl:19:7"));

    let attached = refusal(&loaded, &in_main("Pair.surface", "surface"), "extent");
    assert_eq!(attached, "`Pair.surface` is attached to a type, and no rename follows the uses of that yet");
}

#[test]
fn a_local_does_not_take_the_name_of_a_constant_around_its_function() {
    let main = "scope main;

const outer := fn(value: u64) -> u64 {
    const ceiling := 7;
    const inner := fn(given: u64) -> u64 {
        let held := given;
        return held;
    };
    return inner(value) + ceiling;
};
";
    let loaded = checked(main, SHAPES_SOURCE);
    let refused = refusal(&loaded, &in_main("let held", "held"), "ceiling");
    assert_eq!(refused, written_reason("ceiling", "main.nl:4:11"));
}

/// Binds names in a `case` of two patterns, in a `let` that may fail and in a `for`.
const PATTERNS: &str = "scope main;

const Reading := union {
    celsius: s32;
    kelvin: s32;
    label: String;
};

const degrees := fn(reading: Reading) -> s32 {
    return switch reading {
        case .celsius(amount), .kelvin(amount): { amount };
        case .label(_): { 0 };
    };
};

const degrees_or := fn(found: ?s32) -> s32 {
    let .some(known) := found else {
        return 0;
    };
    return known;
};

const total := fn(count: u64) -> u64 {
    let mut sum: u64 = 0;
    for index in 0..count {
        sum += index;
    }
    return sum;
};
";

#[test]
fn a_name_that_a_pattern_binds_is_renamed_in_every_pattern_that_binds_it() {
    let of_case =
        [in_main("celsius(amount", "amount"), in_main("kelvin(amount", "amount"), in_main("{ amount", "amount")];
    for place in of_case {
        let [main, _] = renamed_of([PATTERNS, SHAPES_SOURCE], &place, "heat");
        assert_eq!(main, PATTERNS.replace("amount", "heat"));
    }
    for place in [in_main("some(known", "known"), in_main("return known", "known")] {
        let [main, _] = renamed_of([PATTERNS, SHAPES_SOURCE], &place, "given");
        assert_eq!(main, PATTERNS.replace("known", "given"));
    }
    for place in [in_main("for index", "index"), in_main("+= index", "index")] {
        let [main, _] = renamed_of([PATTERNS, SHAPES_SOURCE], &place, "step");
        assert_eq!(main, PATTERNS.replace("index", "step"));
    }
}

#[test]
fn what_has_no_name_of_its_own_to_change_is_refused() {
    let loaded = shapes_program();
    let refused = |place: &Place| refusal(&loaded, place, "other");
    assert_eq!(refused(&in_main("wide * tall", "*")), "`u64.(_ * _)` is an operator, not a name");
    let scope = "a scope takes its name from its file, which is renamed on disk";
    assert_eq!(refused(&in_main("shapes := scope \"shapes\"", "\"shapes\"")), scope);

    let main = "scope main;

@c_import(.{ library = \"c\" })
const abs: fn(value: s32) -> s32;

const probe := fn(value: Option(u32)) -> s32 {
    let unnamed := fn(count: u32) -> u32 { return count; };
    return abs(-1);
};
";
    let loaded = checked(main, SHAPES_SOURCE);
    let imported = "`abs` is the C function's own name; state it as the import's symbol first";
    assert_eq!(refusal(&loaded, &in_main("abs(-1)", "abs"), "absolute"), imported);
    assert_eq!(rename(&loaded, &in_main("fn(count", "fn"), "named"), Ok(None), "a function without a name");
    let outside = refusal(&loaded, &in_main("Option(u32)", "Option"), "Maybe");
    assert_eq!(outside, "`Option` is declared outside the project, in `/toolchain/language/core.nl`");
}

#[test]
fn a_use_the_checker_gave_no_meaning_refuses_the_rename() {
    let main = "scope main;

const helper := fn(value: u32) -> u32 {
    return value;
};

const broken := fn() -> u32 {
    let unknown := missing.helper;
    return helper(1);
};
";
    let loaded = program(&[(MAIN, main), (SHAPES, SHAPES_SOURCE)]);
    let refused = refusal(&loaded, &in_main("helper := fn", "helper"), "assist");
    assert_eq!(refused, "what `helper` means at main.nl:8:28 is not known, so it could be left behind");
}

#[test]
fn the_place_a_rename_starts_from_is_the_name_there() {
    let loaded = shapes_program();
    let file = loaded.database.file(Path::new(MAIN)).expect("the program holds main");
    let at = offset(&loaded, &in_main("shapes.half(box", "half"));
    let found = name_renamable(&loaded.database, file, at + 2).ok().flatten().expect("`half` can be renamed");
    assert_eq!((found.name.as_str(), found.location.start, found.location.end), ("half", at, at + 4));
}

/// The checker reads no name of a generic function before a use gives its types.
#[test]
fn a_name_without_a_known_meaning_says_so_instead_of_nothing() {
    let main = "scope main;

const same := fn(value: $T) -> T {
    let kept := value;
    return kept;
};
";
    let loaded = checked(main, SHAPES_SOURCE);
    let refused = refusal(&loaded, &in_main("let kept", "kept"), "held");
    assert_eq!(refused, "what `kept` means here is not known");
    let scope = refusal(&loaded, &in_main("scope main", "main"), "other");
    assert_eq!(scope, "a scope takes its name from its file, which is renamed on disk");
}

#[test]
fn a_use_in_a_file_that_does_not_parse_refuses_the_rename_wherever_it_stands() {
    let place = in_shapes("twice :=", "twice");
    let unread = |at: &str| format!("what `twice` means at {at} is not known, so it could be left behind");
    let program_with = |notes: &str| {
        let main = format!("{MAIN_SOURCE}\nconst notes := scope \"notes\";\n");
        program(&[(MAIN, &main), (SHAPES, SHAPES_SOURCE), ("/project/notes.nl", notes)])
    };
    let without_declaration = program_with("scope notes;\n\nshapes.twice(1);\n");
    assert_eq!(refusal(&without_declaration, &place, "doubled"), unread("notes.nl:3:8"));
    let before_the_first = program_with("scope notes;\n\nshapes.twice(1);\nconst shapes := scope \"shapes\";\n");
    assert_eq!(refusal(&before_the_first, &place, "doubled"), unread("notes.nl:3:8"));
    let named_so = program_with("scope twice;\n\nconst shapes := scope \"shapes\";\n");
    assert!(rename(&named_so, &place, "doubled").is_ok(), "a scope line names its file");
}

const GEO_SHAPES: &str = "/project/geo/shapes.nl";
const AGAIN: &str = "/project/again.nl";

/// A program of several files, the first the root, which checks.
fn checked_files(files: &[(&str, String)]) -> Loaded {
    let written: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
    let loaded = program(&written);
    for &file in loaded.database.files() {
        let unread = loaded.database.file_diagnostics(file);
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(unread.is_empty(), "it is read: {unread:?}\n{files:#?}");
        assert!(diagnostics.is_empty(), "it checks: {diagnostics:?}\n{files:#?}");
    }
    loaded
}

/// The files after the rename, which check as they did before.
fn renamed_files(files: &[(&str, String)], place: &Place, new_name: &str) -> Vec<String> {
    let loaded = checked_files(files);
    let mut replacements = rename(&loaded, place, new_name).expect("the rename is not refused").expect("a name stands");
    replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.location.start));
    let mut after = files.to_vec();
    for Replacement { location, text } in replacements {
        let path = loaded.database.path(location.file).to_str().expect("the path is UTF-8");
        let (_, source) = after.iter_mut().find(|(held, _)| *held == path).expect("only the project's files change");
        source.replace_range(location.start as usize..location.end as usize, &text);
    }
    checked_files(&after);
    after.into_iter().map(|(_, text)| text).collect()
}

/// `again.nl` hands `twice` on under the declaration `brought`, and main takes it from there by a pattern.
fn brought_again(brought: &str) -> [(&'static str, String); 3] {
    let main = "scope main;

const .{ twice } := scope \"again\";

const use := fn(value: u64) -> u64 {
    return twice(value) + twice(1);
};
";
    let again = format!("scope again;\n\nconst shapes := scope \"shapes\";\n{brought}\n");
    [(MAIN, main.to_owned()), (AGAIN, again), (SHAPES, SHAPES_SOURCE.to_owned())]
}

#[test]
fn an_alias_that_a_pattern_of_another_file_brings_changes_there_and_at_every_use() {
    for brought in [
        "pub const twice := shapes.twice;",
        "pub const twice := shapes.half;",
        "pub const .{ half as twice } := scope \"shapes\";",
    ] {
        let files = brought_again(brought);
        let declared = brought.replacen("twice", "doubled", 1);
        let expected =
            [files[0].1.replace("twice", "doubled"), files[1].1.replace(brought, &declared), files[2].1.clone()];
        let from_alias = if brought.contains("as twice") { "as twice" } else { "const twice" };
        let places = [
            in_main("return twice", "twice"),
            in_main("{ twice }", "twice"),
            Place { path: AGAIN, context: from_alias, inside: "twice" },
        ];
        for place in places {
            assert_eq!(renamed_files(&files, &place, "doubled"), expected, "{brought} from {}", place.context);
        }
    }
}

#[test]
fn a_type_s_alias_that_a_pattern_of_another_file_brings_changes_there_and_at_every_use() {
    let main = "scope main;

const .{ Crate } := scope \"again\";

const width := fn(box: Crate) -> u64 {
    return box.width;
};
";
    let again = "scope again;\n\nconst shapes := scope \"shapes\";\npub const Crate := shapes.Box;\n";
    let files = [(MAIN, main.to_owned()), (AGAIN, again.to_owned()), (SHAPES, SHAPES_SOURCE.to_owned())];
    let expected = [main.replace("Crate", "Chest"), again.replace("Crate", "Chest"), SHAPES_SOURCE.to_owned()];
    let of_alias = Place { path: AGAIN, context: "const Crate", inside: "Crate" };
    for place in [in_main("box: Crate", "Crate"), in_main("{ Crate }", "Crate"), of_alias] {
        assert_eq!(renamed_files(&files, &place, "Chest"), expected);
    }
}

#[test]
fn a_name_that_patterns_hand_on_changes_in_every_file_from_any_of_them() {
    let files = brought_again("pub const .{ twice } := scope \"shapes\";");
    let expected: Vec<String> = files.iter().map(|(_, text)| text.replace("twice", "doubled")).collect();
    let places = [
        in_main("return twice", "twice"),
        in_main("{ twice }", "twice"),
        Place { path: AGAIN, context: "{ twice }", inside: "twice" },
        in_shapes("const twice", "twice"),
    ];
    for place in places {
        assert_eq!(renamed_files(&files, &place, "doubled"), expected, "from {}", place.context);
    }

    let files = brought_again("pub const twice := shapes.twice;");
    let again = files[1].1.replace("shapes.twice", "shapes.doubled");
    let after = renamed_files(&files, &in_shapes("const twice", "twice"), "doubled");
    assert_eq!(after, [files[0].1.clone(), again, files[2].1.replace("twice", "doubled")], "the alias keeps its name");
}

#[test]
fn a_new_name_that_a_file_between_writes_is_refused() {
    let mut files = brought_again("pub const .{ twice } := scope \"shapes\";");
    files[1].1.push_str("\nconst doubled := 2;\n");
    let refused = refusal(&checked_files(&files), &in_main("return twice", "twice"), "doubled");
    assert_eq!(refused, written_reason("doubled", "again.nl:6:7"));
}

#[test]
fn a_scope_that_a_pattern_brings_keeps_its_file_s_name_and_gets_one_of_its_own() {
    let main = "scope main;

const .{ shapes } := scope \"geo\";

const use := fn(value: u64) -> u64 {
    return shapes.twice(value) + shapes.half(value);
};
";
    let files = [(MAIN, main.to_owned()), (GEO_SHAPES, SHAPES_SOURCE.to_owned())];
    let expected = main.replace("shapes.", "forms.").replace("{ shapes }", "{ shapes as forms }");
    for place in [in_main("shapes.twice", "shapes"), in_main("{ shapes }", "shapes")] {
        assert_eq!(renamed_files(&files, &place, "forms"), [expected.clone(), SHAPES_SOURCE.to_owned()]);
    }

    let again = "scope again;\n\npub const .{ shapes } := scope \"geo\";\n";
    let main = main.replace("\"geo\"", "\"again\"");
    let files = [(MAIN, main.clone()), (AGAIN, again.to_owned()), (GEO_SHAPES, SHAPES_SOURCE.to_owned())];
    let expected = [main.replace("shapes", "forms"), again.replace("{ shapes }", "{ shapes as forms }")];
    let after = renamed_files(&files, &in_main("shapes.twice", "shapes"), "forms");
    assert_eq!(after[..2], expected, "the pattern that names the file alone keeps its name");
}

#[test]
fn a_scope_that_a_pattern_goes_through_is_not_renamed_and_what_it_brings_is() {
    let main = "scope main;

const .{ shapes = .{ twice } } := scope \"geo\";

const use := fn(value: u64) -> u64 {
    return twice(value);
};
";
    let files = [(MAIN, main.to_owned()), (GEO_SHAPES, SHAPES_SOURCE.to_owned())];
    let expected = files.each_ref().map(|(_, text)| text.replace("twice", "doubled"));
    assert_eq!(renamed_files(&files, &in_main("return twice", "twice"), "doubled"), expected);
    let refused = refusal(&checked_files(&files), &in_main("{ shapes =", "shapes"), "forms");
    assert_eq!(refused, "what `shapes` means here is not known");

    // The scope of a file that a declaration brings has that declaration's name.
    let again = "scope again;\n\npub const shapes := scope \"geo/shapes\";\n";
    let main = main.replace("\"geo\"", "\"again\"");
    let files = [(MAIN, main.clone()), (AGAIN, again.to_owned()), (GEO_SHAPES, SHAPES_SOURCE.to_owned())];
    let expected = [main.replace("shapes", "forms"), again.replace("const shapes", "const forms")];
    for place in [in_main("{ shapes =", "shapes"), Place { path: AGAIN, context: "const shapes", inside: "shapes" }] {
        assert_eq!(renamed_files(&files, &place, "forms")[..2], expected);
    }
}

#[test]
fn a_name_that_a_pattern_cannot_find_is_not_renamed() {
    let mut files = brought_again("pub const .{ twice } := scope \"shapes\";");
    files[1].1 = files[1].1.replace("twice", "missing");
    let written: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
    let loaded = program(&written);
    let refused = refusal(&loaded, &in_main("{ twice }", "twice"), "doubled");
    assert_eq!(refused, "what `twice` means at main.nl:3:10 is not known, so it could be left behind");
    let refused = refusal(&loaded, &in_shapes("const twice", "twice"), "doubled");
    assert_eq!(refused, "what `twice` means at main.nl:3:10 is not known, so it could be left behind");
}

#[test]
fn the_function_a_program_starts_with_keeps_its_name() {
    let main = format!("{MAIN_SOURCE}\nconst main := fn() {{\n}};\n");
    let refused = refusal(&checked(&main, SHAPES_SOURCE), &in_main("const main", "main"), "start");
    assert_eq!(refused, "a program starts with its root file's `main`, which is found by that name");
}

#[test]
fn no_function_becomes_the_one_a_program_starts_with() {
    let refused = refusal(&shapes_program(), &in_main("const area", "area"), "main");
    assert_eq!(refused, "a program starts with its root file's `main`, which `area` would become");
    let after = renamed_of([MAIN_SOURCE, SHAPES_SOURCE], &in_main("const area := fn(box", "box"), "main");
    assert_eq!(after[0], MAIN_SOURCE.replace("box", "main"));
}

#[test]
fn an_enum_is_renamed_and_its_values_are_refused() {
    let main = "scope main;

const .{ Side } := scope \"shapes\";

const flipped := fn(side: Side) -> Side {
    if side == Side.left {
        return .right;
    }
    return switch side {
        case .left: { Side.right };
        case .right: { .left };
    };
};
";
    let shapes = "scope shapes;\n\npub const Side := enum u8 {\n    left;\n    right;\n};\n";
    let sources = [main, shapes];
    for place in [in_main("side: Side", "Side"), in_main("== Side.left", "Side"), in_shapes("const Side", "Side")] {
        let after = renamed_of(sources, &place, "Hand");
        assert_eq!(after, sources.map(|source| source.replace("Side", "Hand")));
    }
    let loaded = checked(main, shapes);
    let value_reason = |name, at| format!("`{name}` at {at} is an enum's value, and no rename follows those yet");
    for (place, at) in [
        (in_main("return .right", "right"), "main.nl:7:17"),
        (in_main("== Side.left", "left"), "main.nl:6:21"),
        (in_main("case .left", "left"), "main.nl:10:15"),
        (in_shapes("left;", "left"), "shapes.nl:4:5"),
    ] {
        assert_eq!(refusal(&loaded, &place, "other"), value_reason(place.inside, at));
    }
    let with_left = format!("{main}\nconst left := fn() {{\n}};\n");
    let refused = refusal(&checked(&with_left, shapes), &in_main("const left", "left"), "other");
    assert_eq!(refused, value_reason("left", "main.nl:6:21"));
    assert_eq!(refusal(&loaded, &in_main("fn(side", "side"), "left"), written_reason("left", "main.nl:6:21"));
}

#[test]
fn a_field_of_the_context_keeps_the_name_that_a_tag_gives_it_and_its_struct_takes_another() {
    let context = "scope context;

pub const Field := struct { name: String; };

@lang(.context)
pub const Context := struct { };
";
    let main = "scope main;

#context.Field.{ name = \"counters\" }
const Counters := struct { frames: u64 = 5; };

const frames_get := fn() -> u64 { return context.counters.frames; };
";
    let loaded = program(&[(MAIN, main), ("/toolchain/std/context.nl", context)]);
    let named = in_main("context.counters", "counters");
    let reason = "`counters` is the field of a context that a struct's tag names, in a text or by its type";
    assert_eq!(refusal(&loaded, &named, "totals"), reason);
    let replaced = rename(&loaded, &in_main("const Counters", "Counters"), "Totals").expect("it is not refused");
    assert_eq!(replaced.expect("a name stands").len(), 1, "the struct's name alone");
}
