//! The parameters of a scope line and the imports that set them, R-229, R-238, R-240: what an import is refused for,
//! which imports share a scope, and what the queries, the editor and a rename say of a scope under arguments.

use std::path::Path;

use frontend::database::SourceFile;
use frontend::editor::describe;
use frontend::loader::Loaded;
use frontend::query::{self, Location};
use frontend::rename::{Replacement, name_renamable, rename_replacements};

use super::project_check;
use crate::query::program;

const MAIN: &str = "/project/main.nl";
const RING: &str = "/project/ring.nl";
const RING_SOURCE: &str = "scope ring(slots: u64 = 8, wide: b8 = false) requires slots > 0;

pub const Ring := struct {
    items: u8[slots] = .{};
};

pub const total: u64 = slots * 2;

pub const Ring.count := fn(self: *Ring) -> u64 {
    return slots;
};
";

/// The errors of a program of `ring.nl` and a `main.nl` below its scope line, each as `<file>:<line>: <message>`.
fn errors(ring: &str, main: &str) -> Vec<String> {
    errors_of(&[("ring.nl", ring), ("main.nl", &format!("scope main;\n{main}"))])
}

fn errors_of(files: &[(&str, &str)]) -> Vec<String> {
    let (_, diagnostics) = project_check(files);
    let errors = diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == "error");
    errors
        .map(|error| {
            let spans = error["spans"].as_array().expect("a diagnostic carries its spans");
            let primary = spans.iter().find(|span| span["primary"] == true).expect("one is primary");
            let path = primary["file"].as_str().expect("a span has its file").trim_start_matches("/project/");
            format!("{path}:{}: {}", primary["line"], error["message"].as_str().expect("an error has its message"))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------- the literal

#[test]
fn an_import_that_does_not_set_the_parameters_as_declared_is_one_error() {
    for (arguments, message) in [
        ("(.{ slot = 1 })", "`ring` has no parameter `slot`"),
        ("(.{ slots = true })", "expected `u64`, found `b8`"),
        ("(.{ slots = -1 })", "`-1` is out of the range of `u64`, 0 to 18446744073709551615"),
        ("(.{ slots = 1, slots = 2 })", "this import sets `slots` twice"),
        ("(1)", "the parameters of `ring` are set by one literal, `.{ name = value }`"),
        ("(.{ slots = 0 })", "`ring` requires `slots > 0`, which is false here"),
    ] {
        let import = format!("const ring := scope \"ring\"{arguments};\nconst unread: u64 = ring.total;\n");
        assert_eq!(errors(RING_SOURCE, &import), [format!("main.nl:2: {message}")], "{arguments}");
        let pattern = format!("const .{{ total }} := scope \"ring\"{arguments};\nconst unread: u64 = total;\n");
        assert_eq!(errors(RING_SOURCE, &pattern), [format!("main.nl:2: {message}")], "a pattern over {arguments}");
    }
}

#[test]
fn a_scope_line_without_parameters_takes_no_arguments() {
    let import = "const ring := scope \"ring\"(.{ slots = 1 });\n";
    assert_eq!(errors("scope ring;\n", import), ["main.nl:2: the scope line of `ring` takes no parameters"]);
}

const REQUIRED: &str = "scope ring(slots: u64);\n\npub const total: u64 = slots;\n";

#[test]
fn a_parameter_without_a_default_is_set_by_every_import() {
    let main = "const none := scope \"ring\";\nconst empty := scope \"ring\"(.{});\nconst set := scope \"ring\"(.{ slots = 3 });\nconst total: u64 = set.total;\n";
    let left_out = "this import of `ring` leaves out `slots`; it sets every parameter without a default";
    assert_eq!(errors(REQUIRED, main), [format!("main.nl:2: {left_out}"), format!("main.nl:3: {left_out}")]);
}

#[test]
fn a_scope_pattern_over_arguments_sets_a_parameter_without_a_default() {
    let ring = "scope ring(slots: u64);\n\npub const Ring := struct {\n    items: u8[slots] = .{};\n};\n";
    let main = |arguments: &str| {
        format!("const .{{ Ring }} := scope \"ring\"{arguments};\nconst unread := fn(kept: *Ring) {{}};\n")
    };
    assert_eq!(errors(ring, &main("(.{ slots = 2 })")), [""; 0]);
    let unset = "main.nl:2: this import of `ring` leaves out `slots`; it sets every parameter without a default";
    assert_eq!(errors(ring, &main("")), [unset]);
}

#[test]
fn a_directory_leads_into_no_file_with_an_unset_parameter() {
    let through = "scope main;\n\nconst lib := scope \"lib\";\n\nconst total: u64 = lib.ring.total;\n";
    let unset = "`ring` has no value here for `slots`, which only an import sets";
    assert_eq!(errors_of(&[("lib/ring.nl", REQUIRED), ("main.nl", through)]), [format!("main.nl:5: {unset}")]);
    let beside = "scope main;\n\nconst lib := scope \"lib\";\n";
    assert!(errors_of(&[("lib/ring.nl", REQUIRED), ("main.nl", beside)]).is_empty(), "a file no name leads into");
}

#[test]
fn a_file_with_parameters_is_checked_on_its_own_with_its_defaults() {
    assert!(errors_of(&[("main.nl", "scope main(slots: u64);\n\nconst total: u64 = slots;\n")]).is_empty());
    let source = "scope main(slots: u64 = true, other: Foo = 3) requires slots;\n";
    let found = [
        "main.nl:1: expected `u64`, found `b8`",
        "main.nl:1: no type named `Foo`",
        "main.nl:1: expected `b8`, found `u64`",
    ];
    assert_eq!(errors_of(&[("main.nl", source)]), found);
}

#[test]
fn a_parameter_that_takes_the_name_of_another_is_one_error_at_the_parameter() {
    let source = "scope main(
    total: u64 = 1,
    u32: u64 = 2,
    size: u64 = 3,
    size: u64 = 4,
    free: u64 = 5,
);
const total: u64 = 6;
const unread: u64 = free;
";
    let found = [
        "main.nl:2: `total` shadows a constant of this file",
        "main.nl:3: `u32` is one of the language's own types",
        "main.nl:5: `size` is declared twice in one scope",
    ];
    assert_eq!(errors_of(&[("main.nl", source)]), found);
}

// -------------------------------------------------------------------------------------------------- scopes and types

#[test]
fn different_arguments_are_distinct_types_and_equal_ones_the_same() {
    let main = "const small := scope \"ring\"(.{ slots = 3 });
const large := scope \"ring\"(.{ slots = 4 });
const same := scope \"ring\"(.{ slots = 1 + 2 });
const given := scope \"ring\"(.{ slots = 3, wide = false });
const .{ Ring } := scope \"ring\"(.{ slots = 3 });
const take := fn(ring: *small.Ring) -> u64 { return ring.count(); };
const both := fn(first: *same.Ring, second: *given.Ring, third: *Ring, other: *large.Ring) {
    let known := take(first) + take(second) + take(third);
    let refused := take(other);
};
";
    let expected = "main.nl:10: expected `*ring(slots = 3).Ring`, found `*ring(slots = 4).Ring`";
    assert_eq!(errors(RING_SOURCE, main), [expected]);
}

#[test]
fn a_parameter_of_any_integer_type_counts_an_array() {
    let ring = "scope ring(slots: s32 = 4);\n\npub const Ring := struct {\n    items: u8[slots] = .{};\n};\n";
    let main = |slots: i32| {
        format!("const ring := scope \"ring\"(.{{ slots = {slots} }});\nconst unread := fn(kept: *ring.Ring) {{}};\n")
    };
    assert_eq!(errors(ring, &main(2)), [""; 0]);
    assert_eq!(errors(ring, &main(-1)), ["ring.nl:4: `-1` is out of the range of `u64`, 0 to 18446744073709551615"]);
}

#[test]
fn a_mistake_in_a_file_under_several_arguments_is_reported_once() {
    let ring = format!("{RING_SOURCE}\nconst mistaken := fn() -> b8 {{ return slots; }};\n");
    let main = "const small := scope \"ring\"(.{ slots = 3 });\nconst large := scope \"ring\"(.{ slots = 4 });\n";
    assert_eq!(errors(&ring, main), ["ring.nl:13: expected `b8`, found `u64`"]);
}

#[test]
fn arguments_that_need_the_scope_they_give_are_a_cycle() {
    let own = "const ring := scope \"ring\"(.{ slots = ring.total });\n";
    let message = "main.nl:2: `ring` needs itself to be computed: `ring` needs `ring`";
    assert_eq!(errors(RING_SOURCE, own), [message]);
    let own = "const .{ total } := scope \"ring\"(.{ slots = total });\n";
    let message = "main.nl:2: `total` needs itself to be computed: `total` needs `total`";
    assert_eq!(errors(RING_SOURCE, own), [message]);
}

#[test]
fn a_scope_that_leads_to_ever_new_arguments_of_itself_is_an_error() {
    let ring = "scope ring(slots: u64 = 8);\n\npub const next := scope \"ring\"(.{ slots = slots + 1 });\n";
    let message = "ring.nl:3: this import leads to more than 256 sets of arguments for one scope";
    assert_eq!(errors(ring, "const ring := scope \"ring\"(.{ slots = 1 });\n"), [message]);
}

const SINGLE: &str = "scope ring(slots: u64 = 8);\n@single\n\npub const total: u64 = slots;\n";
const SINGLE_MESSAGE: &str = "`ring` is `@single`, and this import gives it a second set of arguments";

#[test]
fn a_single_scope_refuses_a_second_set_from_another_file_and_through_a_directory() {
    let middle = "scope middle;\n\npub const .{ total } := scope \"ring\"(.{ slots = 9 });\n";
    let main = "scope main;\n\nconst middle := scope \"middle\";\nconst ring := scope \"ring\";\n";
    let files = [("ring.nl", SINGLE), ("middle.nl", middle), ("main.nl", main)];
    assert_eq!(errors_of(&files), [format!("main.nl:4: {SINGLE_MESSAGE}")]);

    let beside = "scope main;\n\nconst lib := scope \"lib\";\nconst ring := scope \"lib/ring\"(.{ slots = 9 });\n";
    assert!(errors_of(&[("lib/ring.nl", SINGLE), ("main.nl", beside)]).is_empty(), "no name leads into the file");
    let through = format!("{beside}const total: u64 = lib.ring.total;\n");
    let found = errors_of(&[("lib/ring.nl", SINGLE), ("main.nl", &through)]);
    assert_eq!(found, [format!("main.nl:4: {SINGLE_MESSAGE}")]);
}

// ----------------------------------------------------------------------------------------------------------- tools

const MAIN_SOURCE: &str = "scope main;

const slots: u64 = 4;
const small := scope \"ring\"(.{ slots });
const large := scope \"ring\"(.{ slots = 1024, wide = true });
const .{ total } := scope \"ring\"(.{ slots = 16 });

const main := fn() {
    let ring := large.Ring.{};
    let sum := ring.count() + small.total + total + ring.items.count;
};
";

fn ring_program() -> Loaded {
    checked(MAIN_SOURCE, RING_SOURCE)
}

fn checked(main: &str, ring: &str) -> Loaded {
    let loaded = program(&[(MAIN, main), (RING, ring)]);
    for &file in loaded.database.files() {
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(diagnostics.is_empty(), "it checks: {diagnostics:?}\n{main}\n{ring}");
    }
    loaded
}

/// Where `inside` stands in the first `context` of the file at `path`.
#[derive(Clone, Copy)]
struct Spot<'text> {
    path: &'text str,
    context: &'text str,
    inside: &'text str,
}

/// The file and the byte of a spot.
fn place(loaded: &Loaded, Spot { path, context, inside }: Spot<'_>) -> (SourceFile, u32) {
    let file = loaded.database.file(Path::new(path)).expect("the program holds the file");
    let source = str::from_utf8(loaded.database.text(file).bytes()).expect("the file is UTF-8");
    let context_at = source.find(context).expect("the context stands");
    let inside_at = context.find(inside).expect("it is inside");
    (file, u32::try_from(context_at + inside_at).expect("the file is small"))
}

/// Each place as `<file>:<line>`.
fn lines(loaded: &Loaded, places: &[Location]) -> Vec<String> {
    let line = |place: &Location| {
        let before = &loaded.database.text(place.file).bytes()[..place.start as usize];
        let name = loaded.database.path(place.file).file_name().expect("a file has a name").display().to_string();
        format!("{name}:{}", before.iter().filter(|&&byte| byte == b'\n').count() + 1)
    };
    places.iter().map(line).collect()
}

#[test]
fn a_name_reached_through_arguments_is_defined_and_used_in_the_one_file() {
    let loaded = ring_program();
    let database = &loaded.database;
    for (context, inside, defined, used) in [
        ("large.Ring", "Ring", "ring.nl:3", vec!["main.nl:9", "ring.nl:9", "ring.nl:9"]),
        ("ring.count", "count", "ring.nl:9", vec!["main.nl:10"]),
        ("ring.items", "items", "ring.nl:4", vec!["main.nl:10"]),
        ("wide = true", "wide", "ring.nl:1", vec!["main.nl:5"]),
        ("scope \"ring\"(.{ slots = 1024", "\"ring\"", "ring.nl:1", vec!["main.nl:4", "main.nl:5", "main.nl:6"]),
    ] {
        let (file, offset) = place(&loaded, Spot { path: MAIN, context, inside });
        let named = query::target_at(database, file, offset).expect("a name stands there");
        let definition = query::definition(database, named.target).expect("it is declared");
        assert_eq!(lines(&loaded, &[definition]), [defined], "{context}");
        assert_eq!(lines(&loaded, &query::references(database, named.target)), used, "{context}");
    }
    let (file, offset) = place(&loaded, Spot { path: RING, context: "slots > 0", inside: "slots" });
    let slots = query::target_at(database, file, offset).expect("the clause names the parameter").target;
    let used = ["main.nl:4", "main.nl:5", "main.nl:6", "ring.nl:1", "ring.nl:4", "ring.nl:7", "ring.nl:10"];
    assert_eq!(lines(&loaded, &query::references(database, slots)), used);
}

#[test]
fn a_hover_names_the_arguments_of_the_scope_it_stands_in() {
    let loaded = ring_program();
    let (file, offset) = place(&loaded, Spot { path: MAIN, context: "large.Ring", inside: "Ring" });
    let described = describe(&loaded.database, file, offset).expect("`Ring` has a hover");
    assert!(described.facts.contains(&"size 1024, alignment 1".to_owned()), "{described:?}");
    assert!(described.facts.contains(&"in `ring(slots = 1024, wide = true)`".to_owned()), "{described:?}");
    let (file, offset) = place(&loaded, Spot { path: RING, context: "slots * 2", inside: "slots" });
    let described = describe(&loaded.database, file, offset).expect("`slots` has a hover");
    assert!(described.code.contains("slots: u64 = 8"), "{described:?}");
}

/// Main and ring after the rename, which check as they did before.
fn renamed(spot: Spot<'_>, new_name: &str) -> [String; 2] {
    let loaded = ring_program();
    let (file, offset) = place(&loaded, spot);
    let found = name_renamable(&loaded.database, file, offset).expect("it is not refused").expect("a name stands");
    let mut replacements = rename_replacements(&loaded.database, &found, new_name).expect("it is not refused");
    replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.location.start));
    let mut texts = [MAIN_SOURCE.to_owned(), RING_SOURCE.to_owned()];
    for Replacement { location, text } in replacements {
        let is_of_ring = loaded.database.path(location.file) == Path::new(RING);
        texts[usize::from(is_of_ring)].replace_range(location.start as usize..location.end as usize, &text);
    }
    checked(&texts[0], &texts[1]);
    texts
}

#[test]
fn a_rename_of_a_parameter_changes_the_scope_line_its_uses_and_each_import() {
    let expected_main = MAIN_SOURCE.replace("(.{ slots", "(.{ places").replace("places }", "places = slots }");
    let expected_ring = RING_SOURCE.replace("slots", "places");
    for (path, context) in [(RING, "slots: u64"), (RING, "slots > 0"), (RING, "return slots"), (MAIN, "slots = 1024")] {
        let after = renamed(Spot { path, context, inside: "slots" }, "places");
        assert_eq!(after, [expected_main.clone(), expected_ring.clone()], "started at `{context}`");
    }
}

#[test]
fn a_rename_of_the_constant_a_parameter_is_set_from_keeps_the_parameter() {
    let [main, ring] = renamed(Spot { path: MAIN, context: "const slots", inside: "slots" }, "places");
    assert_eq!(main, MAIN_SOURCE.replace("const slots", "const places").replace("{ slots }", "{ slots = places }"));
    assert_eq!(ring, RING_SOURCE);
}

#[test]
fn a_rename_of_what_a_file_under_arguments_declares_follows_every_import() {
    let [main, ring] = renamed(Spot { path: MAIN, context: "small.total", inside: "total" }, "bytes");
    assert_eq!(main, MAIN_SOURCE.replace("total", "bytes"));
    assert_eq!(ring, RING_SOURCE.replace("total", "bytes"));
}
