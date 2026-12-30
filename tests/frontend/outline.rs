//! `crates/frontend/src/outline.rs`: `std/` read declaration by declaration as a program names it: what a program does
//! not name costs and says nothing, what it names is reported where it is wrong, and a file of `std/` given to the
//! command is read whole.

use std::path::{Path, PathBuf};

use backend::lower::spirv_compile;
use frontend::database::{DeclarationKind, SourceText};
use frontend::diagnostic::{Code, Diagnostic, FileId};
use frontend::loader::{self, Layout, Library, Loaded};
use frontend::outline::{OutlineEntry, outline_read};
use fuzz::checkout::{library_path, std_sources};
use harness::jobs::SimulatedExecutor;
use harness::sim::{Platform, Seed};

use super::build_loop::primary_place;
use super::check::{
    CORE_PATH, LIBRARY_PATH, STD_PATH, check_error_text, check_events, check_existing, check_run, codes_and_lines,
    platform_with_std,
};
use super::lines::line_of;
use super::session::{TRACE_PATH, check_run as traced_check_run, lsp_session, span_count, trace_events_parse};

pub(super) const MAIN_PATH: &str = "/project/main.nl";
const PROGRAM: &str =
    "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.CALLED(\"hello\");\n};\n";

/// The checkout's `std/` with `added` at the end of `std/io`, and the file's text.
fn platform_with_io(added: &str) -> (Platform, String) {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(STD_PATH).join("io.nl");
    let text = String::from_utf8(platform.files.read(&path).expect("std/io reads")).expect("std/io is UTF-8");
    let text = format!("{text}\n{added}");
    platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
    (platform, text)
}

fn program_calling(function: &str) -> String {
    PROGRAM.replace("CALLED", function)
}

/// Mistakes of each stage: in a signature, a body, a chain and the syntax.
const MISTAKES: &[(&str, &str)] = &[
    ("pub const broken := fn(text: Absent) { };\n", "text: Absent"),
    ("pub const broken := fn(text: String) {\n    write(1, text.start, missing);\n};\n", "missing"),
    ("pub const broken := fn(text: String) {\n    let same: b8 = 1 == 2 == 3;\n};\n", "1 == 2"),
    ("pub const broken := fn(text: String) {\n    let = 1;\n};\n", "let = 1"),
    (
        "const within := fn(text: Absent) { };\n\npub const broken := fn(text: String) {\n    within(text);\n};\n",
        "text: Absent",
    ),
    ("pub const broken := fn(text: String) { };\n\npub const broken := 5;\n", "broken := 5"),
];

#[test]
fn a_mistake_in_std_is_reported_where_a_program_reads_it() {
    for (declaration, place) in MISTAKES {
        let (platform, text) = platform_with_io(declaration);
        let (_, code, diagnostics) = check_run(&platform, program_calling("println").as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{declaration} is not named: {diagnostics:?}");
        let (_, code, diagnostics) = check_run(&platform, program_calling("broken").as_bytes());
        let of_std = diagnostics.iter().map(primary_place).find(|(file, _)| file.ends_with("std/io.nl"));
        let line = of_std.map(|(_, line)| line);
        assert_eq!((code, line), (1, Some(line_of(text.as_bytes(), place))), "{declaration}: {diagnostics:?}");
        let (code, diagnostics) = check_existing(&platform, &format!("{STD_PATH}/io.nl"));
        assert_eq!(code, 1, "the file read whole reports {declaration}: {diagnostics:?}");
    }
}

/// A mistake in what a body of `std/` declares, and in a body with compile time parameters, stands where it is written,
/// once whatever reads it, R-142: such a body is in error without a word of its own.
#[test]
fn a_mistake_within_a_body_of_std_is_one_error_where_it_stands() {
    let entry = format!(
        "{MISTAKEN_ENTRY}\npub const used := fn(value: $T) -> u64 {{\n    \
                         const MODULE := gpu.spirv(entry);\n    return MODULE.count;\n}};"
    );
    let refused = entry.replace(MISTAKEN_ENTRY, REFUSED_ENTRY);
    for (declared, call, place) in [
        ("pub const used := fn() -> u32 {\n    const X := missing;\n    return X;\n};", "used()", "missing"),
        ("pub const used := fn() -> u32 {\n    const X: u32 = missing;\n    return X;\n};", "used()", "missing"),
        ("pub const used := fn() -> u32 {\n    const X: Missing = 1;\n    return X;\n};", "used()", "Missing"),
        ("pub const used := fn(value: $T) -> u32 {\n    return missing;\n};", "used(true)", "missing"),
        (
            "pub const used := fn(value: $T) -> u32 {\n    const X := missing;\n    return X;\n};",
            "used(true)",
            "missing",
        ),
        (
            "pub const used := fn(value: $T) -> u32 {\n    return missing;\n};",
            "used(true) + held.used(1.5) + held.used(\"a\")",
            "missing",
        ),
        (
            "const inner := fn() -> u32 {\n    const X := missing;\n    return X;\n};\n\
             pub const used := fn(value: $T) -> u32 {\n    const X := inner();\n    return X;\n};",
            "used(true)",
            "missing",
        ),
        (
            "pub const used := fn() -> u32 {\n    const inner := fn() -> u32 {\n        const X := missing;\n        \
             return X;\n    };\n    return inner();\n};",
            "used()",
            "missing",
        ),
        (entry.as_str(), "used(true)", "missing"),
        (refused.as_str(), "used(true)", "entry :="),
        (entry.replace("value: $T", "").as_str(), "used()", "missing"),
        (refused.replace("value: $T", "").as_str(), "used()", "entry :="),
    ] {
        let std = format!("scope zheld;\n\nconst gpu := scope \"std/gpu\";\n\n{declared}\n");
        let main = format!(
            "scope main;\n\nconst held := scope \"std/zheld\";\n\nconst main := fn() {{\n    \
             let value := held.{call};\n}};\n"
        );
        let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, &main)], "zheld", &std);
        let places = places_of(&diagnostics);
        let expected = (format!("{STD_PATH}/zheld.nl"), line_of(std.as_bytes(), place));
        assert_eq!((code, places), (1, vec![expected]), "{declared} {call}: {diagnostics:#?}");
    }
}

/// What a constant or a type says of itself and no signature does: the cycle it is on, R-198, whichever of its
/// declarations starts it, and a field's default of another type.
#[test]
fn a_mistake_in_a_constant_or_a_type_of_std_is_reported_where_a_program_reads_it() {
    for (declarations, used, code, place) in [
        ("pub const FIRST: u32 = NEXT;\nconst NEXT: u32 = FIRST;\n", "FIRST", "N0041", "FIRST: u32"),
        ("pub const LAST: u32 = EARLIER;\nconst EARLIER: u32 = LAST;\n", "LAST", "N0041", "EARLIER: u32"),
        (
            "pub const Left := struct { right: Right; };\nconst Right := struct { left: Left; };\n",
            "Left",
            "N0041",
            "Left :=",
        ),
        ("pub const Held := struct { count: u32 = true; };\n", "Held", "N0009", "Held :="),
        ("pub const Held := struct { count: u32 = LIMIT; };\nconst LIMIT: u32 = ABSENT;\n", "Held", "N0008", "ABSENT"),
    ] {
        let (platform, text) = platform_with_io(declarations);
        let (_, exit, diagnostics) = check_run(&platform, program_calling("println").as_bytes());
        assert_eq!((exit, diagnostics.len()), (0, 0), "{declarations} is not named: {diagnostics:?}");
        let source = match used.ends_with(char::is_uppercase) {
            true => format!("const read := fn() -> u32 {{\n    return io.{used};\n}};\n"),
            false => format!("const read := fn(value: io.{used}) {{ }};\n"),
        };
        let source = format!("scope main;\n\nconst io := scope \"std/io\";\n\n{source}");
        let (_, exit, diagnostics) = check_run(&platform, source.as_bytes());
        let found = (exit, codes_and_lines(&diagnostics));
        assert_eq!(found, (1, vec![(code.to_owned(), line_of(text.as_bytes(), place))]), "{diagnostics:?}");
        assert!(primary_place(&diagnostics[0]).0.ends_with("std/io.nl"), "{diagnostics:?}");
    }
}

/// Instances without an end are R-311's error, and hide no other mistake of the program, R-142.
#[test]
fn an_endless_instantiation_hides_no_mistake_of_the_program() {
    let source = "scope main;\n\nconst grow := fn(value: $T) { let held: ?T = value; grow(held); };\n\n\
                  const main := fn() {\n    let wrong: u8 = true;\n    grow(1);\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let expected = [("N0050".to_owned(), 3), ("N0009".to_owned(), 6)];
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected.to_vec()), "{diagnostics:?}");
}

#[test]
fn a_form_of_a_later_phase_hides_no_mistake_of_std() {
    let (platform, text) = platform_with_io(MISTAKES[1].0);
    let later = "\nconst waits := fn() {\n    defer io.println(\"later\");\n};\n";
    for program in [program_calling("broken") + later, program_calling("println") + later] {
        let is_named = program.contains("broken");
        let (_, _, diagnostics) = check_run(&platform, program.as_bytes());
        let lines: Vec<u64> = diagnostics.iter().map(primary_place).map(|(_, line)| line).collect();
        let expected: Vec<u64> = is_named.then(|| line_of(text.as_bytes(), MISTAKES[1].1)).into_iter().collect();
        assert_eq!(lines, expected, "{diagnostics:?}");
    }
}

/// How many errors a program that stays open reports when it is opened, after an edit of `main.nl` that changes nothing
/// `std/` is read for, after such an edit before its first check, and once an edit writes the mistake into the file of
/// `std/` at `mistaken`; and how many `nya check` does beside a dump, which reads `std/` before it.
fn errors_through_edits(platform: &Platform, source: &str, mistaken: &Path) -> [usize; 5] {
    let errors = |loaded: &Loaded| {
        let files = loaded.database.files().iter();
        files.map(|&file| loaded.file_check(file).0.len()).sum::<usize>()
    };
    let read = |text: &str| SourceText::read(text.as_bytes().to_vec());
    let edit = |loaded: &mut Loaded, path: &Path, text| loaded.database.apply_edit(&[path.to_path_buf()], vec![text]);
    let edited = format!("{source}\nconst unrelated := 1;\n");
    platform.files.write(Path::new(MAIN_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(platform);
    loaded.database.precedence_hold();
    let opened = errors(&loaded);
    edit(&mut loaded, Path::new(MAIN_PATH), read(&edited));
    let after = errors(&loaded);
    let mut loaded = program_load(platform);
    loaded.database.precedence_hold();
    edit(&mut loaded, Path::new(MAIN_PATH), read(&edited));
    let unchecked = errors(&loaded);
    let file = loaded.database.file(mistaken).expect("the program holds the file of std");
    let mistake = loaded.database.text(file).clone();
    let sound = platform_with_std(Seed(0)).files.read(mistaken).expect("the file of std reads");
    edit(&mut loaded, mistaken, SourceText::read(sound));
    errors(&loaded);
    edit(&mut loaded, mistaken, mistake);
    let broken = errors(&loaded);
    let (_, _, events) = check_events(platform, source.as_bytes(), &["-compiler_dump", "fold"]);
    let dumped = events.iter().filter(|event| event["event"] == "diagnostic").count();
    [opened, after, unchecked, broken, dumped]
}

/// Mistakes in what the compiler itself names of `language/core` for a program: a form's template, one that does not
/// parse, a shape's requirement.
#[test]
fn a_mistake_in_std_core_is_reported_where_a_program_uses_it() {
    let path = CORE_PATH.to_owned();
    let form = "pub const (if _ {_}) := fn(condition: b8, $then: meta.Code) -> meta.Code {\n    return quote {\n        \
                switch $condition {";
    let lazy = "pub const (_ and _) := fn(";
    let used_lazy = "scope main;\n\nconst both := fn(left: b8, right: b8) -> b8 {\n    return left and right;\n};\n";
    let requirement = "const Integer.offset: fn(value: Self) -> u64;";
    let offset = "u32.offset: fn(value: u32) -> u64;";
    let sum = "s32.(_ + _): fn(left: s32, right: s32) -> s32;";
    let used_range = "scope main;\n\nconst main := fn() {\n    let count: s32 = 4;\n    let all := 0..count;\n};\n";
    let used_sum = "scope main;\n\nconst next := fn(count: s32) -> s32 {\n    return count + 1;\n};\n";
    let range = "pub const (_ .. _) := fn(start:";
    let option = "type.(?_) := fn(T:";
    let used_pointers = "scope main;\n\nconst sum := fn(a: *s32, b: *s32) -> s32 {\n    return a + b;\n};\n";
    let used_method = "scope main;\n\nconst at := fn(index: u32) -> u64 {\n    return index.offset();\n};\n";
    let used_option = "scope main;\n\nconst same := fn(value: ?u8) -> ?u8 {\n    return value;\n};\n";
    let fields = "pub const Range := struct(T: type) {\n    start: T;";
    let used_type = "scope main;\n\nconst first := fn(run: Range(s32)) -> s32 {\n    return run.start;\n};\n";
    let used_form = "scope main;\n\nconst main := fn() {\n    if true { }\n};\n";
    let used_shape =
        "scope main;\n\nconst at := fn(values: *u8[4], index: u32) -> u8 {\n    return values[index];\n};\n";
    for (from, to, place, used) in [
        (form, form.replace("$condition", "$absent"), "$absent", used_form),
        (form, form.replace("$then: meta.Code", "$then: = meta.Code"), "$then: =", used_form),
        (lazy, format!("{lazy}$more: = 1, "), "$more: =", used_lazy),
        (offset, offset.replace("u64", "Absent"), "u32.offset: fn(value: u32) -> Absent", used_shape),
        (offset, offset.replace("value: u32", "value: = u32"), "u32.offset: fn(value: = u32", used_shape),
        (sum, sum.replace("right: s32", "right: Absent"), "s32.(_ + _): fn(left: s32, right: Absent", used_range),
        (sum, sum.replace("right: s32", "right: Absent"), "s32.(_ + _): fn(left: s32, right: Absent", used_sum),
        (sum, sum.replace("right: s32", "right: = s32"), "s32.(_ + _): fn(left: s32, right: = s32", used_sum),
        (sum, sum.replace("right: s32", "right: Absent"), "s32.(_ + _): fn(left: s32, right: Absent", used_pointers),
        (sum, sum.replace("right: s32", "right: = s32"), "s32.(_ + _): fn(left: s32, right: = s32", used_pointers),
        (offset, offset.replace("value: u32", "value: = u32"), "u32.offset: fn(value: = u32", used_method),
        (range, range.replace("start:", "start: ="), "(_ .. _) := fn(start: =", used_range),
        (option, option.replace("(T:", "(T: ="), "type.(?_) := fn(T: =", used_option),
        (fields, fields.replace("start: T", "start: = T"), "start: = T", used_type),
        (requirement, requirement.replace("u64", "Absent"), "-> Absent", used_shape),
    ] {
        let platform = platform_with_std(Seed(0));
        let core = String::from_utf8(platform.files.read(Path::new(&path)).expect("core reads")).expect("UTF-8");
        assert_eq!(core.matches(from).count(), 1, "language/core declares {from}");
        let core = core.replace(from, &to);
        platform.files.write(Path::new(&path), core.as_bytes()).expect("the simulated file system writes");
        let (_, code, diagnostics) = check_run(&platform, b"scope main;\n");
        // Every chain folds by the heads of operators, so one that does not parse is read by every program.
        let errors = usize::from(place.ends_with(": ="));
        assert_eq!((usize::from(code), diagnostics.len()), (errors, errors), "{to} is not used: {diagnostics:?}");
        let (_, code, diagnostics) = check_run(&platform, used.as_bytes());
        let places: Vec<_> = diagnostics.iter().map(primary_place).collect();
        assert_eq!(code, 1, "{to}: {diagnostics:?}");
        assert!(places.contains(&(path.clone(), line_of(core.as_bytes(), place))), "{to}: {places:?}");
        assert!(places.iter().all(|(file, _)| file == &path), "{to} is the one mistake: {diagnostics:?}");
        for (source, found) in [("scope main;\n", errors), (used, diagnostics.len())] {
            assert_eq!(errors_through_edits(&platform, source, Path::new(&path)), [found; 5], "{to} under {source}");
        }
    }
}

/// The same for a form an imported file of `std/` declares.
#[test]
fn a_mistake_in_a_form_of_an_imported_std_file_is_reported_where_a_program_uses_it() {
    let form = "\nconst meta := scope \"std/meta\";\n\npub const (retry _ {_}) := fn(count: b8, $body: meta.Code) -> \
                meta.Code {\n    return quote {\n        switch $count {\n            case true: { $body };\n            \
                case false: {};\n        }\n    };\n};\n";
    let used = program_calling("println").replace("};\n", "    retry true { }\n};\n");
    for (added, place) in [
        (form.to_owned(), None),
        (form.replace("$count {", "$absent {"), Some("$absent")),
        (form.replace("$body: meta", "$body: = meta"), Some("$body: =")),
    ] {
        let (platform, text) = platform_with_io(&added);
        let (_, code, diagnostics) = check_run(&platform, program_calling("println").as_bytes());
        let errors = usize::from(place.is_some_and(|place| place.ends_with(": =")));
        assert_eq!((usize::from(code), diagnostics.len()), (errors, errors), "{added} is not used: {diagnostics:?}");
        let (_, code, diagnostics) = check_run(&platform, used.as_bytes());
        let places: Vec<_> = diagnostics.iter().map(primary_place).collect();
        let expected = place.map(|place| (format!("{STD_PATH}/io.nl"), line_of(text.as_bytes(), place)));
        assert_eq!(code, u8::from(place.is_some()), "{added}: {diagnostics:?}");
        assert!(places.iter().all(|found| Some(found) == expected.as_ref()), "{added}: {diagnostics:?}");
        for (source, found) in [(program_calling("println"), errors), (used.clone(), diagnostics.len())] {
            assert_eq!(
                errors_through_edits(&platform, &source, Path::new(OF_STD)),
                [found; 5],
                "{added} under {source}"
            );
        }
    }
}

/// A cycle through a declaration that also names something of `std/` is the one error of R-198.
#[test]
fn a_cycle_that_names_std_is_one_error() {
    let source = b"scope main;\n\nconst Node := struct {\n    next: Node;\n    text: String;\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source);
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec![Code::NeedsItself.to_string()]), "{diagnostics:?}");
}

pub(super) fn program_load(platform: &Platform) -> Loaded {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    loader::load(platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(MAIN_PATH), spirv_compile)
}

/// The answer after an edit is that of a database built from the same files, COMPILER_SPEC, Live invariants: a
/// mistake in `std/` is reported while the program names it, whichever file is asked first.
#[test]
fn an_edit_that_names_a_mistake_no_longer_does_not_report_it() {
    let (platform, _) = platform_with_io(MISTAKES[0].0);
    let [clean, broken] = ["println", "broken"].map(program_calling);
    platform.files.write(Path::new(MAIN_PATH), clean.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    for (text, errors) in [(&clean, 0), (&broken, 1), (&clean, 0), (&broken, 1)] {
        let read = SourceText::read(text.as_bytes().to_vec());
        loaded.database.apply_edit(&[PathBuf::from(MAIN_PATH)], vec![read]);
        let files = loaded.database.files();
        let of_std = files.iter().filter(|&&file| loaded.database.path(file).starts_with(LIBRARY_PATH));
        let found: usize = of_std.map(|&file| loaded.database.file_check_diagnostics(file).len()).sum();
        assert_eq!(found, errors, "{text}");
    }
}

/// A type of `std/` that an operator, a member and a field reach is read through them.
#[test]
fn what_a_program_reads_reaches_further_declarations() {
    let added = "pub const Count := struct {\n    value: u64;\n};\n\npub const Count.next := fn(count: Count) -> Count \
                 {\n    return .{ value = count.value + STEP };\n};\n\nconst STEP: u64 = 2;\n";
    let (platform, _) = platform_with_io(added);
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\nconst after := fn(count: io.Count) -> u64 {\n    \
                  return count.next().value;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let missing = source.replace(".next()", ".before()");
    let (_, code, diagnostics) = check_run(&platform, missing.as_bytes());
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec![Code::NameUnknown.to_string()]), "{diagnostics:?}");
}

/// What a file of `std/` attaches to a type of another scope is found by no file that does not import it, R-222, though
/// the program holds the file.
#[test]
fn what_an_unimported_std_file_attaches_is_not_found() {
    let (platform, _) =
        platform_with_io("pub const u16.tripled := fn(value: u16) -> u16 {\n    return value * 3;\n};\n");
    let library = "scope library;\n\nconst io := scope \"std/io\";\n\npub const greet := fn() {\n    \
                   io.println(\"hello\");\n};\n";
    platform.files.write(Path::new("/project/library.nl"), library.as_bytes()).expect("the file system writes");
    let source = b"scope main;\n\nconst library := scope \"library\";\n\nconst main := fn() {\n    \
                   library.greet();\n};\n\nconst nine := fn(value: u16) -> u16 {\n    \
                   return value.tripled();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec![Code::NameUnknown.to_string()]), "{diagnostics:?}");
}

/// A program over the scopes of `std/` that import others whole: each holds files with mistakes that it never names.
const SHADER_PROGRAM: &str = "scope main;

const io := scope \"std/io\";
const gpu := scope \"std/gpu\";
const math := scope \"std/math\";
const rect := scope \"std/rect\";

const Varying := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

@shader(.vertex)
const triangle_vertex := fn(@gpu.vertex_index index: u32) -> Varying {
    let x: f32 = if index == 0 { -0.5 } else { if index == 1 { 0.5 } else { 0.0 } };
    let y: f32 = if ((index << 1) & 4) == 4 { 0.5 } else { -0.5 };
    return Varying.{ position = .{ x, y, 0.0, 1.0 }, color = .{ 1.0, 0.0, 0.0 } };
};

@shader(.fragment)
const triangle_fragment := fn(input: Varying) -> @gpu.target(0) f32x4 {
    return .{ input.color.x, input.color.y, input.color.z, 1.0 };
};

const main := fn() {
    let area := rect.Rect.{ width = 2.0 };
    if area.is_empty() { io.println(\"empty\"); }
    let turn: f64 = math.tau;
    if turn > 6.28 { io.println(\"turn\"); }
};
";

#[test]
fn a_program_reads_of_the_std_files_it_imports_what_it_names() {
    let platform = platform_with_std(Seed(0));
    for scope in ["gpu", "math", "rect", "convert"] {
        let source = program_calling("println")
            .replace("const main", &format!("const used := scope \"std/{scope}\";\n\nconst main"));
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "std/{scope}: {diagnostics:?}");
    }
    let (_, code, diagnostics) = check_run(&platform, SHADER_PROGRAM.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// The user's own mistakes are reported beside whatever `std/` holds unread, a chain's too, whose fold reads the
/// operators of every file.
#[test]
fn a_mistake_beside_an_import_of_much_of_std_is_reported() {
    let platform = platform_with_std(Seed(0));
    for (written, mistaken, code) in [
        ("turn > 6.28", "turn > 6.28 > 1.0", "N0022"),
        ("math.tau", "math.absent", "N0008"),
        ("@gpu.target(0) f32x4", "@gpu.target(0) Absent", "N0008"),
    ] {
        let source = SHADER_PROGRAM.replace(written, mistaken);
        let (_, exit, diagnostics) = check_run(&platform, source.as_bytes());
        let found = codes_and_lines(&diagnostics);
        let line = line_of(source.as_bytes(), mistaken);
        assert_eq!(exit, 1, "{mistaken}: {diagnostics:?}");
        assert!(found.contains(&(code.to_owned(), line)), "{mistaken}: {diagnostics:?}");
        assert!(diagnostics.iter().all(|one| primary_place(one).0 == MAIN_PATH), "{mistaken}: {diagnostics:?}");
    }
}

/// Files of `std/` in each shape that a scope pattern, a tag or a scope with parameters gives them, and the mistake in
/// one is reported once a program names what holds it. `USED` is what the program calls.
#[test]
fn a_mistake_in_a_std_file_of_any_shape_is_reported_where_a_program_reads_it() {
    let used = "pub const used := fn() { };\n";
    for (scope_line, declarations, place) in [
        (
            "scope shaped;",
            "const .{ io as output } := scope \"std\";\npub const broken := fn() {\n    output.absent();\n};\n",
            "output.absent",
        ),
        (
            "scope shaped;",
            "const .{ absent } := scope \"std\";\npub const broken := fn() {\n    absent.call();\n};\n",
            "const .{ absent }",
        ),
        (
            "scope shaped;",
            "const gone := scope \"std/absent\";\npub const broken := fn() {\n    gone.call();\n};\n",
            "const gone",
        ),
        ("scope shaped;", "#absent.Tag\npub const broken := fn(text: Absent) { };\n", "text: Absent"),
        (
            "scope shaped;",
            "const unread := fn() -> struct { of: Missing; } {\n    return .{};\n};\n\
             pub const broken := fn(text: Absent) { };\n",
            "text: Absent",
        ),
        (
            "scope shaped(count: u64 = 1) requires count > 0;",
            "pub const broken := fn(text: Absent) { };\n",
            "text: Absent",
        ),
    ] {
        let platform = platform_with_std(Seed(0));
        let text = format!("{scope_line}\n\n{used}{declarations}");
        let path = Path::new(STD_PATH).join("shaped.nl");
        platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
        let calling = |name: &str| {
            format!(
                "scope main;\n\nconst shaped := scope \"std/shaped\";\n\nconst main := fn() {{\n    shaped.{name}();\n}};\n"
            )
        };
        let (_, code, diagnostics) = check_run(&platform, calling("used").as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{declarations} is not named: {diagnostics:?}");
        let (_, code, diagnostics) = check_run(&platform, calling("broken").as_bytes());
        let place = ("/shaped.nl", line_of(text.as_bytes(), place));
        let is_there = |one: &serde_json::Value| {
            let (file, line) = primary_place(one);
            file.ends_with(place.0) && line == place.1
        };
        assert_eq!(code, 1, "{declarations}: {diagnostics:?}");
        assert!(diagnostics.iter().any(is_there), "{declarations}: {diagnostics:?}");
    }
}

/// Every file of `std/` has an outline, or a program that imports it pays for all it holds, and the outline declares
/// what the tree does.
#[test]
fn the_outline_of_each_std_file_declares_what_its_tree_does() {
    let platform = platform_with_std(Seed(0));
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let roots: Vec<PathBuf> = std_sources().map(|(path, _)| Path::new(LIBRARY_PATH).join(path)).collect();
    let loaded = loader::load_roots(&platform, &SimulatedExecutor::new(Seed(0)), layout, &roots, spirv_compile);
    for &file in loaded.database.files() {
        let path = loaded.database.path(file).display();
        let bytes = loaded.database.text(file).bytes();
        let outline = outline_read(bytes).unwrap_or_else(|| panic!("{path} has no outline"));
        // The names of a pattern over a scope with arguments stand in the outline alone: P5 binds them.
        let is_awaited = |entry: &&OutlineEntry| entry.in_pattern && entry.kind == DeclarationKind::Import;
        let outlined = outline.entries.iter().filter(|entry| !is_awaited(entry));
        let outlined: Vec<_> = outlined.map(|entry| (entry.span[0], entry.key, entry.kind, entry.public)).collect();
        let summary = loaded.database.file_summary(file);
        let is_pattern = |name: [u32; 2], kind: DeclarationKind| name[0] == name[1] && kind == DeclarationKind::Import;
        let parsed = summary.entries.iter().zip(&summary.declarations);
        let parsed: Vec<_> = parsed
            .filter(|(entry, _)| !is_pattern(entry.name, entry.kind))
            .map(|(entry, &declaration)| {
                let key = loaded.database.declaration_key(declaration).signature as u64;
                (entry.start, key, entry.kind, entry.public)
            })
            .collect();
        let differing = outlined.iter().zip(&parsed).find(|(outlined, parsed)| outlined != parsed);
        assert!(differing.is_none(), "{path}: {differing:?}");
        assert_eq!(outlined.len(), parsed.len(), "{path}");
    }
}

/// What no program names is held to the rules here: the files every program reads, each read whole.
#[test]
fn the_files_of_std_a_program_reads_check_clean_as_the_one_given() {
    let platform = platform_with_std(Seed(0));
    for path in ["core.nl", "io.nl", "meta.nl"].map(library_path) {
        let path = Path::new(LIBRARY_PATH).join(path).display().to_string();
        let (code, diagnostics) = check_existing(&platform, &path);
        assert_eq!((code, diagnostics.len()), (0, 0), "{path}: {diagnostics:?}");
    }
}

/// The load's dump says which files are read by their outline: `std/`, and none of the project.
#[test]
fn the_load_dump_names_the_outlined_files() {
    let platform = platform_with_std(Seed(0));
    let source = program_calling("println");
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "load"]);
    assert_eq!(code, 0, "{events:?}");
    let files = events.iter().filter(|event| event["event"] == "dump");
    let outlined: Vec<bool> = files
        .map(|event| {
            let path = event["path"].as_str().unwrap_or_default();
            assert_eq!(event["outlined"], path.starts_with(LIBRARY_PATH), "{event}");
            event["outlined"] == true
        })
        .collect();
    let io = events.iter().find(|event| event["path"] == format!("{STD_PATH}/io.nl")).expect("io loads");
    let named = io["declarations"].as_array().expect("a list").iter().any(|named| named["name"] == "println");
    assert!(named, "an outline's names are dumped: {io}");
    assert_eq!(outlined.iter().filter(|&&outlined| outlined).count(), 3, "core, io and meta: {outlined:?}");
}

/// An outline has the paths of the imports as the checker decodes them, so the file that one names is loaded.
#[test]
fn an_import_of_an_outlined_file_by_a_path_with_an_escape_is_loaded() {
    let (platform, _) = platform_with_io("\nconst extra := scope \"std/\\u{65}xtra\";\n");
    let extra = Path::new(STD_PATH).join("extra.nl");
    platform.files.write(&extra, b"scope extra;\n").expect("the simulated file system writes");
    let main = b"scope main;\n\nconst io := scope \"std/io\";\n";
    platform.files.write(Path::new(MAIN_PATH), main).expect("the simulated file system writes");
    let loaded = program_load(&platform);
    assert!(loaded.database.file(&extra).is_some(), "{:?}", loaded.imports_refused);
}

/// The check of an outlined file asks all the program reads and passes over the forms of a later phase it meets, which
/// the file that holds one still names after it.
#[test]
fn a_form_of_a_later_phase_is_named_by_its_file_whichever_is_checked_first() {
    let source = b"scope main;\n\nconst Kind := union u8 { first; };\n";
    for std_first in [false, true] {
        let platform = platform_with_std(Seed(0));
        platform.files.write(Path::new(MAIN_PATH), source).expect("the simulated file system writes");
        let loaded = program_load(&platform);
        let mut files = loaded.database.files().to_vec();
        files.sort_by_key(|&file| loaded.database.path(file).starts_with(LIBRARY_PATH) != std_first);
        let forms: Vec<_> = files.iter().map(|&file| (file, loaded.file_check(file).1)).collect();
        let main = loaded.database.file(Path::new(MAIN_PATH)).expect("main loads");
        let form = forms.iter().find(|(file, _)| *file == main).and_then(|(_, form)| form.as_ref());
        assert_eq!(form.map(|form| form.0), Some("P6"), "std/ checked first: {std_first}");
    }
}

/// A form of a later phase in what a function of `std/` names is met while the names the program reads are found, and
/// the file that holds it still names it, so no command goes on to lower the program.
#[test]
fn a_form_of_a_later_phase_behind_a_function_of_std_is_refused_with_its_phase() {
    let waits = "\nconst Kind := union u8 { first; };\npub const waits := fn(text: String) {\n    let kind: Kind = .first;\n};\n";
    let main = program_calling("waits");
    for std_first in [false, true] {
        let (platform, _) = platform_with_io(waits);
        platform.files.write(Path::new(MAIN_PATH), main.as_bytes()).expect("the simulated file system writes");
        let loaded = program_load(&platform);
        let mut files = loaded.database.files().to_vec();
        files.sort_by_key(|&file| loaded.database.path(file).starts_with(LIBRARY_PATH) != std_first);
        let forms: Vec<_> = files.iter().filter_map(|&file| loaded.file_check(file).1).map(|form| form.0).collect();
        assert_eq!(forms.first(), Some(&"P6"), "std/ checked first: {std_first}");
    }
    let (platform, _) = platform_with_io(waits);
    let answer = check_error_text(&platform, main.as_bytes());
    assert_eq!(answer, (2, "nya check: not supported yet: P6\n".to_owned()));
}

/// Two forms of different phases, each in what only an instance reaches, so no file names either: what follows the check
/// of the files refuses the program, and with the same phase in whatever order the files were checked.
#[test]
fn a_form_no_file_names_is_refused_before_the_lowering_whichever_file_is_checked_first() {
    let waits = "\npub const waits := fn(value: $T) {\n    const Kind := union u8 { first; };\n    let kind: Kind = .first;\n};\n";
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\nconst Pair := struct(T: type) { first: T; second: T; };\n\
                  const hold := fn(value: $T) {\n    let pair: Pair(T) = .{ first = value, second = value };\n    \
                  defer { }\n};\nconst main := fn() {\n    io.waits(\"hello\");\n    hold(true);\n};\n";
    let phases = [false, true].map(|std_first| {
        let (platform, _) = platform_with_io(waits);
        platform.files.write(Path::new(MAIN_PATH), source.as_bytes()).expect("the simulated file system writes");
        let mut loaded = program_load(&platform);
        let mut files = loaded.database.files().to_vec();
        files.sort_by_key(|&file| loaded.database.path(file).starts_with(LIBRARY_PATH) != std_first);
        for &file in &files {
            let (diagnostics, _) = loaded.file_check(file);
            assert!(diagnostics.is_empty(), "std/ checked first: {std_first}: {diagnostics:?}");
        }
        let executor = SimulatedExecutor::new(Seed(0));
        harness::crash::not_supported_catch(|| loaded.database.functions_lower(&executor).count).map_err(|form| form.0)
    });
    assert!(phases[0].is_err(), "a program that holds a form of a later phase lowers");
    assert_eq!(phases[0], phases[1]);
}

const WAITS: &str =
    "\nconst Kind := union u8 { first; };\npub const waits := fn(text: String) {\n    let kind: Kind = .first;\n};\n";

/// A form in what one name of `std/` reads hides no mistake of another name of the same file, R-142.
#[test]
fn a_form_of_a_later_phase_in_std_hides_no_mistake_of_the_same_file() {
    let (platform, text) = platform_with_io(&format!("{WAITS}pub const broken := fn(text: Absent) {{ }};\n"));
    let program = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.waits(\"hello\");\n    \
                   io.broken(\"hello\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, program.as_bytes());
    let line = line_of(text.as_bytes(), "Absent");
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(Code::NameUnknown.to_string(), line)]));
}

/// After an edit that takes the last use of a function of `std/` with a form of a later phase, the program lowers; one
/// that brings it back is refused again.
#[test]
fn an_edit_that_leaves_a_form_of_a_later_phase_lets_the_program_lower() {
    let (platform, _) = platform_with_io(WAITS);
    let [clean, waits] = ["println", "waits"].map(program_calling);
    platform.files.write(Path::new(MAIN_PATH), waits.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    for (text, phase) in [(&waits, Some("P6")), (&clean, None), (&waits, Some("P6")), (&clean, None)] {
        let read = SourceText::read(text.as_bytes().to_vec());
        loaded.database.apply_edit(&[PathBuf::from(MAIN_PATH)], vec![read]);
        for &file in loaded.database.files() {
            let (diagnostics, form) = loaded.file_check(file);
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert!(phase.is_some() || form.is_none(), "{text}");
        }
        let executor = SimulatedExecutor::new(Seed(0));
        let lowered = harness::crash::not_supported_catch(|| loaded.database.functions_lower(&executor).count);
        assert_eq!(lowered.err().map(|form| form.0), phase, "{text}");
    }
}

const OF_STD: &str = "/toolchain/std/io.nl";

/// How often a run outlined a file, which each database does once with every file of `std/` it reads.
fn outlines(events: &[serde_json::Value]) -> usize {
    span_count(events, "file_outline")
}

/// The files of `std/` that `nya check <path>` outlines.
fn files_outlined(platform: &Platform, path: &str) -> usize {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded = loader::load(platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(path), spirv_compile);
    loaded.database.files().iter().filter(|&&file| loaded.database.is_outlined(file)).count()
}

/// A mistake in `std/`, a form of a later phase there and both leave a check with the one database it loaded, for a
/// program that names them and for the file given to the command.
#[test]
fn a_check_reads_the_program_once_whatever_is_wrong_in_std() {
    let both = format!("{WAITS}{}", MISTAKES[0].0);
    let use_both = program_calling("waits") + "\nconst also := fn() {\n    io.broken(\"hello\");\n};\n";
    for (added, main, path) in [
        ("", program_calling("println"), MAIN_PATH),
        (MISTAKES[0].0, program_calling("broken"), MAIN_PATH),
        (WAITS, program_calling("waits"), MAIN_PATH),
        (both.as_str(), use_both.clone(), MAIN_PATH),
        ("", program_calling("println"), OF_STD),
        (MISTAKES[0].0, program_calling("println"), OF_STD),
        (WAITS, program_calling("println"), OF_STD),
        (both.as_str(), program_calling("println"), OF_STD),
    ] {
        let (platform, _) = platform_with_io(added);
        platform.files.write(Path::new(MAIN_PATH), main.as_bytes()).expect("the simulated file system writes");
        let files = files_outlined(&platform, path);
        let (_, _, events) = traced_check_run(&platform, path, &[]);
        assert_eq!(outlines(&events), files, "{path} beside {added}");
        let query = ["query", "type", "-at", &format!("{path}:3:7"), "-compiler_trace", TRACE_PATH].map(str::to_owned);
        cli::run(&query, &platform);
        let trace = platform.files.read(Path::new(TRACE_PATH)).expect("the query writes its trace");
        let events = trace_events_parse(&trace);
        assert_eq!(outlines(&events), files, "a query of {path} beside {added}");
    }
}

/// So does the server, through edits that take the last use of a mistake and bring it back.
#[test]
fn an_edit_reads_no_file_of_std_again_whatever_is_wrong_there() {
    let [clean, broken] = ["println", "broken"].map(program_calling);
    for added in [MISTAKES[0].0.to_owned(), format!("{WAITS}{}", MISTAKES[0].0)] {
        let (platform, _) = platform_with_io(&added);
        platform.files.write(Path::new(MAIN_PATH), broken.as_bytes()).expect("the simulated file system writes");
        let changes = [clean.clone(), broken.clone(), clean.clone()];
        let [opened, edited] = [&changes[..0], &changes[..]].map(|changes| {
            let session = lsp_session(&platform, &broken, changes, &[]);
            assert_eq!(session.code, 0);
            outlines(&session.events)
        });
        assert_eq!(edited, opened, "three edits of main.nl beside {added}");
        // The session then opens `core`, `io` and `meta` of `std/`, which are read over their own folder, R-442:
        // `core` alone, and `io` with what it imports, `meta` among it.
        let read = [MAIN_PATH, "/toolchain/language/core.nl", OF_STD].map(|path| files_outlined(&platform, path));
        assert_eq!(opened, read.iter().sum::<usize>(), "{read:?} opened beside {added}");
    }
}

/// A name the program read once and an edit of `std/` broke since is not reported, whatever was clean before.
#[test]
fn an_edit_that_breaks_a_name_of_std_no_longer_read_reports_nothing() {
    let sound = "pub const broken := fn(text: String) { };\n";
    let (platform, text) = platform_with_io(sound);
    let [clean, broken] = ["println", "broken"].map(program_calling);
    platform.files.write(Path::new(MAIN_PATH), broken.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    let mistaken = text.replace(sound, MISTAKES[0].0);
    let edits = [(MAIN_PATH, &broken, 0), (MAIN_PATH, &clean, 0), (OF_STD, &mistaken, 0), (MAIN_PATH, &broken, 1)];
    for (path, text, errors) in edits {
        let read = SourceText::read(text.as_bytes().to_vec());
        loaded.database.apply_edit(&[PathBuf::from(path)], vec![read]);
        let files = loaded.database.files();
        let found: usize = files.iter().map(|&file| loaded.database.file_check_diagnostics(file).len()).sum();
        assert_eq!(found, errors, "{path} edited to {text}");
    }
}

/// The program's own files, each a path and a text.
type ProjectFiles<'files> = &'files [(&'files str, &'files str)];

/// `nya check` of the first file, beside the others and one more file of `std/`: the exit code and the diagnostics.
fn check_beside_std(own: ProjectFiles<'_>, std_name: &str, std_text: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let std_path = format!("{STD_PATH}/{std_name}.nl");
    for (path, text) in own.iter().copied().chain([(std_path.as_str(), std_text)]) {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    check_existing(&platform, own[0].0)
}

/// The files and lines the diagnostics stand at.
fn places_of(diagnostics: &[serde_json::Value]) -> Vec<(String, u64)> {
    diagnostics.iter().map(primary_place).collect()
}

/// A path that names nothing is an error of each import that the program reads, whichever was loaded first: here the
/// import in `std/` that nothing reads is one round before the program's own.
#[test]
fn a_missing_path_of_the_program_is_reported_whatever_std_imports() {
    let shaped = "scope zshaped;\n\nconst gone := scope \"std/absent\";\npub const used := fn() { };\n";
    let main = "scope main;\n\nconst shaped := scope \"std/zshaped\";\nconst a := scope \"a\";\n\n\
                const main := fn() {\n    shaped.used();\n    a.run();\n};\n";
    let a = "scope a;\n\nconst b := scope \"b\";\n\npub const run := fn() {\n    b.run();\n};\n";
    let importing =
        "scope b;\n\nconst gone := scope \"std/absent\";\n\npub const run := fn() {\n    gone.call();\n};\n";
    let clean = "scope b;\n\npub const run := fn() { };\n";
    let files = |b| [(MAIN_PATH, main), ("/project/a.nl", a), ("/project/b.nl", b)];
    let (code, diagnostics) = check_beside_std(&files(importing), "zshaped", shaped);
    assert_eq!((code, places_of(&diagnostics)), (1, vec![("/project/b.nl".to_owned(), 3)]), "{diagnostics:?}");
    let (code, diagnostics) = check_beside_std(&files(clean), "zshaped", shaped);
    assert_eq!((code, diagnostics.len()), (0, 0), "the program reads no import of `gone`: {diagnostics:?}");
}

/// An operator that a file of `std/` puts into one group and the program into another is the program's mistake,
/// wherever the project stands beside `lib/`.
#[test]
fn an_operator_of_the_program_that_std_groups_otherwise_is_reported_at_the_program_s() {
    let head = "scope zjoined;\n\npub const used := fn() { };\npub const Box := struct { count: u32; };\n";
    let body = "pub const Box.(_ <+> _) := fn(left: Box, right: Box) -> Box {\n    return left;\n};\n";
    let own = "const Mask := struct { bits: u32; };\nMARK const Mask.(_ <+> _) := fn(left: Mask, right: Mask) -> Mask {\n    \
               return left;\n};\n";
    let main = format!(
        "scope main;\n\nconst joined := scope \"std/zjoined\";\n\n{own}const main := fn() {{\n    joined.used();\n}};\n"
    );
    for (of_std, of_program) in [
        ("@precedence(.multiply) ", "@precedence(.add)"),
        ("", ""),
        ("@precedence(.multiply) ", "@precedence(.absent)"),
    ] {
        let main = main.replace("MARK", of_program);
        for project in ["/aa", "/project", "/zz"] {
            let path = format!("{project}/main.nl");
            let files = [(path.as_str(), main.as_str())];
            let (code, diagnostics) = check_beside_std(&files, "zjoined", &format!("{head}{of_std}{body}"));
            let line = line_of(main.as_bytes(), "const Mask.(");
            let found = (code, places_of(&diagnostics));
            assert_eq!(found, (1, vec![(path.clone(), line)]), "{of_program} beside {of_std}: {diagnostics:?}");
        }
    }
}

/// A chain of the program over an operator that a file of `std/` alone declares, and declares wrong, has no error of
/// its own: that of the declaration is reported, and nothing of an operator the chain does not name.
#[test]
fn an_operator_of_std_in_error_is_reported_where_a_chain_of_the_program_names_it() {
    let body = "fn(left: Box, right: Box) -> Box {\n    return left;\n};\n";
    let main = "scope main;\n\nconst joined := scope \"std/zjoined\";\n\nconst main := fn() {\n    let one: u32 = 1;\n    \
                let two := one <%> one <%> one;\n    joined.used();\n};\n";
    for mark in ["", "@precedence(.absent) ", "@precedence(absent.group) ", "@precedence(4) "] {
        let joined = format!(
            "scope zjoined;\n\nconst absent := scope \"std/absent\";\npub const used := fn() {{ }};\npub const Box := \
             struct {{ count: u32; }};\npub const Box.(_ <+> _) := {body}{mark}pub const Box.(_ <%> _) := {body}"
        );
        let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, main)], "zjoined", &joined);
        let place = if mark.contains("absent.") { "scope \"std/absent\"" } else { "Box.(_ <%> _)" };
        let there = vec![(format!("{STD_PATH}/zjoined.nl"), line_of(joined.as_bytes(), place))];
        assert_eq!((code, places_of(&diagnostics)), (1, there), "{mark}: {diagnostics:?}");
    }
}

/// A group of the program that closes a cycle through the groups of `std/` is the program's mistake.
#[test]
fn a_group_of_the_program_that_closes_a_cycle_through_std_is_reported_at_the_program_s() {
    let ordered = "scope zordered;\n\nconst meta := scope \"std/meta\";\n\npub const used := fn() { };\n\
                   pub const GROUPS := meta.precedence_groups(.{\n    .loose = .{ associativity = .left },\n    \
                   .tight = .{ higher_than = .{ .loose }, associativity = .left },\n});\n";
    let main = "scope main;\n\nconst meta := scope \"std/meta\";\nconst ordered := scope \"std/zordered\";\n\n\
                const GROUPS := meta.precedence_groups(.{\n    .between = .{ higher_than = .{ ordered.tight }, \
                lower_than = .{ ordered.loose } },\n});\n\nconst main := fn() {\n    ordered.used();\n};\n";
    for project in ["/aa", "/project", "/zz"] {
        let path = format!("{project}/main.nl");
        let (code, mut diagnostics) = check_beside_std(&[(path.as_str(), main)], "zordered", ordered);
        // No program declares groups yet: the call itself is an error too.
        diagnostics.retain(|diagnostic| diagnostic["code"] == Code::PrecedenceInvalid.to_string());
        let line = line_of(main.as_bytes(), ".between");
        assert_eq!((code, places_of(&diagnostics)), (1, vec![(path.clone(), line)]), "{diagnostics:?}");
    }
}

/// An entry of `std/` that `gpu.spirv` takes is a declaration the program reads, and so is what the entry calls.
#[test]
fn a_mistake_in_a_shader_entry_of_std_is_reported_where_a_program_takes_its_spirv() {
    let entry = "scope zentries;\n\nconst gpu := scope \"std/gpu\";\n\nconst shifted := fn(vertex: u32) -> f32 {\n    \
                 return if vertex > 1 { 1 } else { 0 };\n};\n\n@shader(.vertex)\npub const entry := \
                 fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {\n    return .{ shifted(vertex), 0, 0, 1 };\n};\n";
    let main = |used: &str| {
        format!(
            "scope main;\n\nconst gpu := scope \"std/gpu\";\nconst entries := scope \"std/zentries\";\n\n{used}\n\n\
             const main := fn() {{ }};\n"
        )
    };
    let taken = main("const MODULE := gpu.spirv(entries.entry);");
    for (from, to) in [
        ("shifted(vertex), 0", "shifted(missing), 0"),
        ("{ 1 } else { 0 }", "{ absent } else { 0 }"),
        ("return if vertex > 1 { 1 } else { 0 };", "return shifted(vertex);"),
        ("vertex: u32) -> f32 {", "vertex: Absent) -> f32 {"),
        ("-> @gpu.position f32x4", "-> @gpu.position f32x3"),
    ] {
        let mistaken = entry.replace(from, to);
        assert_ne!(mistaken, entry);
        let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, &taken)], "zentries", &mistaken);
        let is_there = places_of(&diagnostics).iter().all(|(file, _)| file.ends_with("zentries.nl"));
        assert_eq!(code, 1, "{to}: {diagnostics:?}");
        assert!(!diagnostics.is_empty(), "{to}");
        assert!(is_there, "{to}: {diagnostics:?}");
        let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, &main(""))], "zentries", &mistaken);
        assert_eq!((code, diagnostics.len()), (0, 0), "{to} is not read: {diagnostics:?}");
    }
    let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, &taken)], "zentries", entry);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    // Taken within `std/`, by a body that reports its mistakes, by one that does not, and by both: `REFUSED_ENTRY`
    // breaks a rule of the back end alone, `MISTAKEN_ENTRY` one of the check.
    for entry in [REFUSED_ENTRY, MISTAKEN_ENTRY] {
        for (taking, used) in [
            ("pub const generic_of := fn(value: $T) -> Slice(*u8) { return gpu.spirv(entry); };", "generic_of(true)"),
            ("pub const plain_of := fn() -> Slice(*u8) { return gpu.spirv(entry); };", "plain_of()"),
            ("pub const HELD := gpu.spirv(entry);", "HELD"),
            ("const HELD := gpu.spirv(entry);\npub const COUNT := HELD.count;", "COUNT"),
            (
                "pub const HELD := gpu.spirv(entry);\n\
                 pub const generic_of := fn(value: $T) -> Slice(*u8) { return HELD; };",
                "generic_of(true)",
            ),
            (
                "const plain_of := fn() -> Slice(*u8) { return gpu.spirv(entry); };\n\
                 pub const generic_of := fn(value: $T) -> Slice(*u8) {\n    \
                 let plain := plain_of();\n    return gpu.spirv(entry);\n};",
                "generic_of(true)",
            ),
        ] {
            let std = format!("scope zentries;\n\nconst gpu := scope \"std/gpu\";\n\n{entry}\n{taking}\n");
            let main = format!(
                "scope main;\n\nconst entries := scope \"std/zentries\";\n\n\
                 const main := fn() {{\n    let bytes := entries.{used};\n}};\n"
            );
            let (code, diagnostics) = check_beside_std(&[(MAIN_PATH, &main)], "zentries", &std);
            let is_there = places_of(&diagnostics).iter().all(|(file, _)| file.ends_with("zentries.nl"));
            assert_eq!(code, 1, "{entry}{taking}: {diagnostics:#?}");
            assert_eq!(diagnostics.len(), 1, "{entry}{taking}: {diagnostics:#?}");
            assert!(is_there, "{entry}{taking}: {diagnostics:#?}");
        }
    }
}

/// An entry of `std/` that only the back end refuses, its vector behind a pointer in a uniform.
const REFUSED_ENTRY: &str = "const Far := struct { at: *f32x4; };\n@shader(.vertex)\n\
                             pub const entry := fn(@gpu.uniform(0) far: *Far) -> @gpu.position f32x4 {\n    \
                             return .{ 0, 0, 0, 1 };\n};";

/// An entry of `std/` whose body has a mistake.
const MISTAKEN_ENTRY: &str = "@shader(.vertex)\npub const entry := fn() -> @gpu.position f32x4 {\n    \
                              return .{ missing, 0, 0, 1 };\n};";

/// The program of `OWN_MISTAKES`, one file each of what a program declares.
const OWN_FILES: [(&str, &str); 3] = [
    (
        MAIN_PATH,
        "scope main;

const io := scope \"std/io\";
const zheld := scope \"std/zheld\";
const shapes := scope \"shapes\";

const main := fn() {
    zheld.used();
    io.println(\"hello\");
    shapes.run();
};
",
    ),
    (
        "/project/shapes.nl",
        "scope shapes;

const gpu := scope \"std/gpu\";
const deep := scope \"deep\";

const LIMIT: u32 = 4;
const Mask := struct { bits: u32 = 4; };
const cleared := fn(mask: Mask) -> u32 {
    return mask.bits;
};
@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    return if vertex > 2 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};
const MODULE := gpu.spirv(entry);

pub const run := fn() {
    let mask: Mask = .{};
    let joined := cleared(mask) + mask.bits * LIMIT;
    deep.run();
};
",
    ),
    // Loaded a round after what `std/` holds beside `used`.
    (
        "/project/deep.nl",
        "scope deep;

const text := scope \"std/io\";

pub const run := fn() {
    text.println(\"deep\");
};
",
    ),
];

/// Heads of an operator beside the function they replace, in a group that is none and in none.
const GROUPED_ABSENTLY: &str =
    "@precedence(.absent) const Mask.(_ <+> _) := fn(mask: Mask, other: Mask) -> u32 { return 1; };
const cleared := fn(mask: Mask) -> u32 {";
const UNGROUPED: &str = "const Mask.(_ <-> _) := fn(mask: Mask, other: Mask) -> u32 { return 1; };
const cleared := fn(mask: Mask) -> u32 {";

/// A mistake in each kind of declaration: what it replaces, by what, and the text of the line that reports it.
const OWN_MISTAKES: &[[&str; 3]] = &[
    ["const io := scope \"std/io\";", "const io := scope \"std/absent\";", "std/absent"],
    ["const shapes := scope \"shapes\";", "const shapes := scope \"absent\";", "\"absent\""],
    ["const text := scope \"std/io\";", "const text := scope \"std/absent\";", "std/absent"],
    ["io.println(", "io.absent(", "io.absent"],
    ["const LIMIT: u32 = 4", "const LIMIT: u32 = true", "u32 = true"],
    ["bits: u32 = 4", "bits: Absent = 4", "Absent"],
    ["const cleared := fn(mask: Mask) -> u32 {", GROUPED_ABSENTLY, ".absent"],
    ["const cleared := fn(mask: Mask) -> u32 {", UNGROUPED, "<->"],
    ["    return mask.bits;", "    return missing;", "missing"],
    ["vertex > 2", "vertex > true", "vertex > true"],
    ["-> @gpu.position f32x4", "-> f32x4", "const entry"],
    ["gpu.spirv(entry)", "gpu.spirv(run)", "gpu.spirv(run)"],
    ["mask.bits * LIMIT", "mask.bits * missing", "missing"],
    ["mask.bits * LIMIT", "mask.bits <%> LIMIT", "<%>"],
];

/// What a file of `std/` that the program imports may hold beside `used`, which the program names: nothing, or the same
/// names, paths, operators and groups, with mistakes of their own.
const HELD_BY_STD: &[&str] = &[
    "",
    "const absent := scope \"std/absent\";\nconst also := scope \"absent\";\n",
    "const io := scope \"std/absent\";\npub const broken := fn(text: Absent) {\n    io.call(missing);\n};\n",
    "pub const Box := struct { of: u32; };\n@precedence(.multiply) pub const Box.(_ <+> _) := fn(left: Box, right: Box) -> \
     Box {\n    return left;\n};\n",
    "pub const Box := struct { of: u32; };\npub const Box.(_ <-> _) := fn(left: Box, right: Box) -> Box {\n    return \
     left;\n};\n",
    "const absent := scope \"std/absent\";\npub const Box := struct { of: u32; };\n@precedence(absent.group) pub const \
     Box.(_ <+> _) := fn(left: Box, right: Box) -> Box {\n    return left;\n};\n",
    "const meta := scope \"std/meta\";\npub const GROUPS := meta.precedence_groups(.{\n    .between = .{ \
     higher_than = .{ .absent } },\n    .between = .{ higher_than = .{ .add } },\n    .wrong = 4,\n});\n",
    "const gpu := scope \"std/gpu\";\n@shader(.vertex)\npub const entry := fn() -> @gpu.position f32x4 {\n    return \
     missing;\n};\npub const MODULE := gpu.spirv(entry);\n",
];

/// Whatever `std/` holds, a mistake in any declaration of the program's own files is reported there, and no program is
/// refused for a body in error that nothing reports.
#[test]
fn a_mistake_in_a_file_of_the_program_is_reported_whatever_std_holds() {
    for held in HELD_BY_STD {
        let std_text = format!("scope zheld;\n\npub const used := fn() {{ }};\n{held}");
        let checked = |files: ProjectFiles<'_>| {
            let platform = platform_with_std(Seed(0));
            let std_path = format!("{STD_PATH}/zheld.nl");
            for (path, text) in files.iter().copied().chain([(std_path.as_str(), std_text.as_str())]) {
                platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
            }
            let loaded = program_load(&platform);
            let mut waits_for = None;
            let places: Vec<(PathBuf, Diagnostic)> = loaded
                .database
                .files()
                .iter()
                .flat_map(|&file| {
                    let (found, form) = loaded.file_check(file);
                    waits_for = waits_for.or(form);
                    let place = |one: &Diagnostic| {
                        let own = one.primary().map_or(FileId(0), |label| label.span.file);
                        loaded.database.path(loaded.database.diagnostic_file(file, own)).to_path_buf()
                    };
                    found.into_iter().map(|one| (place(&one), one)).collect::<Vec<_>>()
                })
                .collect();
            // An operator outside the prelude waits for its phase, which refuses the program with a message of its own.
            if places.is_empty() && waits_for.is_none() {
                loaded.database.bodies_clean_assert();
            }
            places
        };
        checked(&OWN_FILES);
        for [from, to, place] in OWN_MISTAKES {
            let index = OWN_FILES.iter().position(|(_, text)| text.contains(from)).expect("a file holds it");
            let mistaken = OWN_FILES[index].1.replacen(from, to, 1);
            let mut files = OWN_FILES;
            files[index].1 = &mistaken;
            let found = checked(&files);
            let is_there = |(path, diagnostic): &(PathBuf, Diagnostic)| {
                let start = diagnostic.primary().map_or(0, |label| label.span.start as usize);
                let line = mistaken.bytes().take(start).filter(|&byte| byte == b'\n').count();
                path == Path::new(files[index].0) && mistaken.lines().nth(line).is_some_and(|text| text.contains(place))
            };
            assert!(found.iter().any(is_there), "`{to}` beside `{held}`: {found:#?}");
        }
    }
}

/// The binding of a shipped C library, R-403, holds thousands of declarations of which a program calls a few: those it
/// names are checked, and the file read whole reports every one.
#[test]
fn a_binding_is_checked_by_the_names_a_program_reads() {
    let platform = platform_with_std(Seed(0));
    let binding = "scope drawing;\n\n@c_import\npub const drawing_start: fn(flags: u32);\n\n\
                   @c_import\npub const drawing_mistaken: fn(flags: Absent);\n";
    let path = Path::new(LIBRARY_PATH).join("bindings/drawing.ni");
    platform.files.write(&path, binding.as_bytes()).expect("the simulated file system writes");
    let program = |called: &str| {
        format!(
            "scope main;\n\nconst drawing := scope \"drawing\";\n\nconst main := fn() {{\n    \
             drawing.{called}(1);\n}};\n"
        )
    };
    let (_, code, diagnostics) = check_run(&platform, program("drawing_start").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "the mistaken one is not named: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, program("drawing_mistaken").as_bytes());
    let of_binding = diagnostics.iter().map(primary_place).find(|(file, _)| file.ends_with("bindings/drawing.ni"));
    let line = of_binding.map(|(_, line)| line);
    assert_eq!((code, line), (1, Some(line_of(binding.as_bytes(), "Absent"))), "{diagnostics:?}");
    let (code, diagnostics) = check_existing(&platform, path.to_str().expect("the path is UTF-8"));
    assert_eq!(code, 1, "the file read whole reports it: {diagnostics:?}");
}
