//! A check on several threads, R-015: it says what one thread says, whatever the program holds, and its bodies, its
//! files' reports and its lowerings do run at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::database::{Database, SourceText};
use frontend::diagnostic::Label;
use frontend::loader::Loaded;
use fuzz::session::Script;
use harness::jobs::watched_run;
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};
use lsp_server::Message;
use nya_native::meter::{MeterRun, Owner};
use serde_json::Value;

use crate::check::platform_with_std;
use crate::query;
use crate::refusals::{Ended, nya_run};

const THREADS: &[&str] = &["2", "8", "32"];
const SEEDS: &[&str] = &["1", "2", "3", "4", "5", "6"];

/// A file beside others: functions that call each other and `shared`'s templates, constants that read each other, and
/// what `extra` adds.
fn file_text(name: &str, imports: &str, extra: &str) -> String {
    let mut text = format!("scope {name};\n\n{imports}\n{extra}\n");
    text.push_str("const LEVEL_0: u64 = 1;\nconst step_0 := fn(value: u64) -> u64 {\n    return value;\n};\n");
    for index in 1..24 {
        let before = index - 1;
        text.push_str(&format!(
            "const LEVEL_{index}: u64 = LEVEL_{before} + step_{before}({index});\n\
             const step_{index} := fn(value: u64) -> u64 {{\n    let held := shared.held(value);\n    \
             return shared.held(held) + LEVEL_{index} + step_{before}(value);\n}};\n"
        ));
    }
    text
}

const SHARED: &str = "scope shared;\n\npub const held := fn(value: $T) -> T {\n    return inner(value);\n};\n\n\
    const inner := fn(value: $T) -> T {\n    return value;\n};\n";
const IMPORT_SHARED: &str = "const shared := scope \"shared\";\n";

/// A program of five files, `extras` in the first ones.
fn program(extras: &[&str]) -> Vec<(String, String)> {
    let names = ["alpha", "beta", "gamma"];
    let extra = |index: usize| extras.get(index).copied().unwrap_or_default();
    let mut imports = IMPORT_SHARED.to_owned();
    let mut files = vec![("shared.nl".to_owned(), SHARED.to_owned())];
    for (index, name) in names.iter().enumerate() {
        imports.push_str(&format!("const {name} := scope \"{name}\";\n"));
        files.push((format!("{name}.nl"), file_text(name, IMPORT_SHARED, extra(index + 1))));
    }
    let main = file_text("main", &imports, extra(0));
    files.push((
        "main.nl".to_owned(),
        format!("{main}\nconst main := fn() {{\n    let last := step_23(LEVEL_23);\n}};\n"),
    ));
    files
}

const WRONG: &str = "const wrong := fn() -> u32 {\n    return true;\n};\n";
const CIRCLE: &str = "const FIRST: u64 = SECOND + 1;\nconst SECOND: u64 = FIRST;\nconst reads := fn() -> u64 {\n    return SECOND;\n};\n";
const FAILS: &str = "const zero := fn() -> u64 {\n    return 0;\n};\nconst DIVIDED: u64 = 1 / zero();\nconst READS: u64 = DIVIDED + 1;\n";
const ENDLESS: &str = "const grow := fn(value: $T) {\n    grow(&value);\n};\nconst grows := fn() {\n    let one: u64 = 1;\n    grow(one);\n};\n";
/// Each level of instances has twice those of the one before, and none is the last.
const DOUBLING: &str = "const doubles := fn(value: $T) {\n    doubles(&value);\n    doubles((value, value));\n};\nconst starts := fn() {\n    let one: u64 = 1;\n    doubles(one);\n};\n";
const WAITS_FOR_P3: &str = "const letters := fn() {\n    let letter := 'a';\n};\n";
const WAITS_FOR_P6: &str = "const Point := struct {\n    x: u32;\n};\nconst equals := fn(a: Point, b: Point) -> b8 {\n    return a == b;\n};\n";
const WRONG_INSTANCE: &str = "const other := fn(value: $T) -> u32 {\n    return value;\n};\nconst others := fn() {\n    let one: b8 = true;\n    let given := other(one);\n};\n";
const BROKEN: &str = "const broken := fn( {\n";

const PROGRAMS: &[&[&str]] = &[
    &[],
    &[WRONG, "", WRONG],
    &["", CIRCLE, FAILS, CIRCLE],
    &[FAILS, "", WRONG_INSTANCE],
    &["", WAITS_FOR_P6, WAITS_FOR_P3],
    &[WAITS_FOR_P3, WRONG, WAITS_FOR_P6],
    &["", "", ENDLESS],
    &["", ENDLESS, WRONG],
    &["", DOUBLING],
    &["", "", BROKEN, WRONG],
];

fn said(ended: &Ended) -> (u8, &str, &str) {
    (ended.code, ended.output.as_str(), ended.error.as_str())
}

/// The program's files written for a run on real threads; the path of its root.
fn program_write(case: &str, files: &[(String, String)]) -> String {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (name.as_str(), text.as_bytes())).collect();
    crate::word(&crate::case_write(&Platform::real(), case, &files).join("main.nl")).to_owned()
}

#[test]
fn a_check_on_several_threads_says_what_one_thread_says() {
    for (index, extras) in PROGRAMS.iter().enumerate() {
        let main = program_write(&format!("threads_{index}"), &program(extras));
        for flags in [&["-format", "short"][..], &["-compiler_dump", "check", "-format", "short"]] {
            let run = |threads: &str| {
                nya_run(&Platform::real(), &[&["check", &main, "-compiler_threads", threads], flags].concat())
            };
            let expected = run("1");
            for threads in THREADS {
                assert_eq!(said(&run(threads)), said(&expected), "{threads} threads: {extras:?}");
            }
        }
    }
}

/// Two circles that share `S7`, more than eight evaluations below the way into them: which one is met first follows
/// from what is known by then.
const CIRCLES: &str = "\
    scope main;\n\
    \n\
    const meta := scope \"std/meta\";\n\
    const E1 := enum u32 { a = B1; };\n\
    const B1: u32 = g1();\n\
    const g1 := fn() -> u32 { let s: u64 = z2(); return 1; };\n\
    const S2 := struct { v: E2; };\n\
    const E2 := enum u32 { a = B2; };\n\
    const B2: u32 = g2();\n\
    const g2 := fn() -> u32 { let s: ?S3 = .none; return 1; };\n\
    const S3 := struct { v: u8[N3]; };\n\
    const N3: u64 = g3();\n\
    const O3 := struct { v: u8; };\n\
    const O3.go3 := fn(self: O3) -> ?S4 { return .none; };\n\
    const g3 := fn() -> u64 { let o: O3 = .{ v = 1 }; let q := o.go3(); return 1; };\n\
    const S4 := struct { v: u8[N4]; };\n\
    const N4 := B4 + 1;\n\
    const B4: u64 = g4();\n\
    const g4 := fn() -> u64 { let s: ?S5 = .none; return 1; };\n\
    const S5 := struct { v: E5; };\n\
    const E5 := enum u32 { a = B5; };\n\
    const B5: u32 = g5();\n\
    const g5 := fn() -> u32 { if true { let s: ?S6 = .none; } return 1; };\n\
    const S6 := struct { v: u8[M6]; };\n\
    const M6 := N6;\n\
    const N6: u64 = g6();\n\
    const g6 := fn() -> u64 { return w6(); };\n\
    const w6 := fn() -> u64 { if true { if true { if true { let s: ?(S7, u8) = .none; } } } return 1; };\n\
    const S7 := struct { v: u8[N7]; };\n\
    const N7: u64 = g7();\n\
    const O7 := struct { v: u8; };\n\
    const O7.go7 := fn(self: O7) -> ?S8 { return .none; };\n\
    const g7 := fn() -> u64 { let o: O7 = .{ v = 1 }; let q := o.go7(); let zz: ?S4 = .none; return 1; };\n\
    const S8 := struct { v: u8[N8]; };\n\
    const N8: u64 = h8(true);\n\
    const h8 := fn(v: $T) -> u64 requires k8(T) { let zz: u64 = meta.size_of(S7); return 1; };\n\
    const k8 := fn(T: type) -> b8 { let s: u64 = z9(); return true; };\n\
    const z2 := fn() -> u64 { return meta.size_of(S2); };\n\
    const S9 := struct { v: ?u8; };\n\
    const z9 := fn() -> u64 { return meta.size_of(S9); };\n\
    const main := fn() { let s: ?S2 = .none; };\n";

#[test]
fn a_circle_that_another_one_shares_is_reported_alike_on_every_count_of_threads() {
    let main = program_write("threads_circles", &[("main.nl".to_owned(), CIRCLES.to_owned())]);
    let run = |flags: &[&str]| nya_run(&Platform::real(), &[&["check", &main, "-format", "short"], flags].concat());
    let expected = run(&["-compiler_threads", "1"]);
    assert_eq!(expected.output.matches("error[N0041]").count(), 1, "{}{}", expected.output, expected.error);
    for threads in THREADS {
        assert_eq!(said(&run(&["-compiler_threads", threads])), said(&expected), "{threads} threads");
    }
    for seed in SEEDS {
        assert_eq!(said(&run(&["-compiler_seed", seed])), said(&expected), "seed {seed}");
    }
}

/// Each level calls the next in five ways, over arguments that neither nest nor become more: eight of five types, of
/// which there are 390,625 lists.
#[test]
fn instances_that_multiply_over_few_types_are_refused_alike_on_every_count_of_threads() {
    const LEVELS: usize = 16;
    let calls = |level: usize| -> String {
        let call = |given: &str| format!(" d{level}(p1, p2, p3, p4, p5, p6, p7, {given});");
        ["true", "u8.(1)", "u16.(1)", "u32.(1)", "u64.(1)"].map(call).concat()
    };
    let parameters = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| format!("p{index}: $T{index}")).join(", ");
    let level = |index: usize| {
        let calls = if index < LEVELS { calls(index + 1) } else { String::new() };
        format!("const d{index} := fn({parameters}) {{{calls} }};\n")
    };
    let levels: String = (0..=LEVELS).map(level).collect();
    let text = format!("scope main;\n\n{levels}const main := fn() {{ d0({}); }};\n", ["true"; 8].join(", "));
    let main = program_write("threads_multiply", &[("main.nl".to_owned(), text)]);
    let run =
        |threads: &str| nya_run(&Platform::real(), &["check", &main, "-format", "short", "-compiler_threads", threads]);
    let expected = run("1");
    assert_eq!(expected.output.matches("error[").count(), 1, "{}{}", expected.output, expected.error);
    assert_eq!(expected.output.matches("error[N0050]").count(), 1, "{}", expected.output);
    for threads in THREADS {
        assert_eq!(said(&run(threads)), said(&expected), "{threads} threads");
    }
}

const SCOPES: [&str; 2] = ["ring", "pool"];
const SCOPE_CHECK_NS_LIMIT: u64 = 60_000_000_000;

/// What a file may read: its own names, and the members of its imports `s0`, `s1` and on.
#[derive(Clone, Copy)]
struct Readable<'read> {
    own: &'read [&'read str],
    imports: u64,
}

/// A number that a file writes, of what it may read. Only a file that may call `f` itself calls what runs of another
/// scope: one `f` that came back to itself would run to the limit of steps.
fn number_draw(random: &mut Random, readable: Readable<'_>, depth: u32) -> String {
    let Readable { own, imports } = readable;
    let kinds = if depth == 0 { 3 } else { 7 };
    match random.below(kinds) {
        6 if own.contains(&"f()") && random.below(4) == 0 => "within()".to_owned(),
        1 if imports > 0 => {
            let is_calling = own.contains(&"f()") || own.contains(&"m");
            let member =
                ["v", "w", "f()", "over(true)", "read()"][random.below(if is_calling { 5 } else { 2 }) as usize];
            format!("s{}.{member}", random.below(imports))
        }
        2 | 6 if !own.is_empty() => own[random.below(own.len() as u64) as usize].to_owned(),
        3 => format!("({} + 1)", number_draw(random, readable, depth - 1)),
        4 => format!("({} % 3)", number_draw(random, readable, depth - 1)),
        5 => {
            let [tested, then, other] = [(); 3].map(|()| number_draw(random, readable, depth - 1));
            format!("(if {tested} == {} {{ {then} }} else {{ {other} }})", random.below(4))
        }
        _ => random.below(5).to_string(),
    }
}

/// A call of a function, a template or a macro, of the file itself or through one of its imports.
fn call_draw(random: &mut Random, imports: u64) -> String {
    let called = ["f()", "over(true)", "read()"][random.below(3) as usize];
    match random.below(imports + 1) {
        0 => called.to_owned(),
        import => format!("s{}.{called}", import - 1),
    }
}

/// An import's scope and arguments, of the first `parameters` of `PARAMETERS`.
fn import_draw(random: &mut Random, readable: Readable<'_>, parameters: usize) -> String {
    let scope = SCOPES[random.below(2) as usize];
    let set = PARAMETERS[..parameters].iter().filter(|_| random.below(3) > 0).collect::<Vec<_>>();
    let is_of_scope = readable.own.contains(&"f()");
    let set = set.into_iter().map(|name| {
        let value = match is_of_scope && random.below(4) == 0 {
            true => call_draw(random, readable.imports),
            false => number_draw(random, readable, 1),
        };
        format!("{name} = {value}")
    });
    format!("scope \"{scope}\"(.{{ {} }})", set.collect::<Vec<String>>().join(", "))
}

/// `count` imports of the files with parameters, whose arguments read `own` names and each other.
fn imports_draw(random: &mut Random, readable: Readable<'_>, parameters: usize) -> String {
    let import = |index: u64| format!("const s{index} := {};\n", import_draw(random, readable, parameters));
    (0..readable.imports).map(import).collect()
}

/// A function whose body has an import of its own, mostly one that leads round through some scopes of the file and back:
/// a clause that calls it stands on that circle, near and past the evaluations that stand in each other.
fn within_draw(random: &mut Random, name: &str, own: &[&str]) -> String {
    let import = match random.below(4) {
        0 => import_draw(random, Readable { own, imports: 0 }, 1),
        _ => format!("scope \"{name}\"(.{{ n = n % {} + 1 }})", 1 + random.below(12)),
    };
    let member = ["v", "w"][random.below(2) as usize];
    format!("pub const within := fn() -> u64 {{ const q := {import}; return q.{member}; }};\n")
}

const PARAMETERS: [&str; 3] = ["n", "k", "j"];

/// A file whose parameters, clause, imports, constants, functions, templates and types read each other.
fn scope_draw(random: &mut Random, name: &str, parameters: usize) -> String {
    let count = random.below(3);
    let named = [&PARAMETERS[..parameters], &["v", "w"]].concat();
    let has_pattern = random.below(3) == 0;
    let own = [&named[..], &["f()"], if has_pattern { &["bound"] } else { &[] }].concat();
    let pattern = match has_pattern {
        true => {
            let import = import_draw(random, Readable { own: &own, imports: count }, parameters);
            format!("const .{{ v as bound }} := {import};\n")
        }
        false => String::new(),
    };
    let mut number = |own: &[&str], depth: u32| number_draw(random, Readable { own, imports: count }, depth);
    let line = PARAMETERS[..parameters].iter().enumerate().map(|(index, parameter)| {
        let default = number(if index == 0 { &[] } else { &["n", "v"] }, 0);
        format!("{parameter}: u64 = {default}")
    });
    let line = line.collect::<Vec<String>>().join(", ");
    let [first, second] = [2, 2].map(|depth| number(&own, depth));
    let returned = number(&named, 2);
    let held = number(&named, 0);
    let [quoted, over] = [1, 1].map(|depth| number(&named, depth));
    let called = if count > 0 { "s0.g()" } else { "g()" };
    let clause = number(&own, 1);
    let clause = match random.below(5) {
        0 => format!(" requires {clause} < 9"),
        1 => format!(" requires {} < 9", call_draw(random, count)),
        2 => " requires within() < 90".to_owned(),
        _ => String::new(),
    };
    let within = within_draw(random, name, &own);
    // A macro may lead back to itself: its calls end at 64 levels.
    let quoted = if count > 0 && random.below(3) == 0 { "s0.read()".to_owned() } else { quoted };
    let single = if random.below(6) == 0 { "@single\n" } else { "" };
    let declared = if random.below(2) == 0 { ": u64 =" } else { " :=" };
    let inner = match random.below(3) {
        0 if count > 0 => "inner: s0.T; ",
        1 if count > 0 => "inner: ?*s0.T; ",
        _ => "",
    };
    let imports = imports_draw(random, Readable { own: &own, imports: count }, parameters);
    format!(
        "scope {name}({line}){clause};\n{single}\nconst meta := scope \"std/meta\";\n{imports}{pattern}\
         pub const v: u64 = {first};\npub const w{declared} {second};\n\
         pub const f := fn() -> u64 {{ return {returned}; }};\npub const g := fn() -> u64 {{ return {called}; }};\n\
         pub const over := fn(value: $V) -> u64 {{ return {over}; }};\n{within}\
         pub const read := fn() -> meta.Code {{ return quote {{ {quoted} }}; }};\n\
         pub const T := struct {{ {inner}items: u8[{held}]; }};\n"
    )
}

/// What is known of the errors that a drawn program gives: nothing, or the code of each.
#[derive(Clone, Copy)]
enum Known {
    Nothing,
    Codes(&'static [&'static str]),
}

/// Checks a program of scopes under arguments on one thread, whose errors are the known ones, and on more, which say
/// the same. The error is why the seed that drew it fails.
fn scopes_check(case: &str, files: &[(String, String)], known: Known) -> Result<(), String> {
    let main = program_write(case, files);
    let check = move |_| {
        let run = |threads: &str| {
            nya_run(&Platform::real(), &["check", &main, "-format", "short", "-compiler_threads", threads])
        };
        let expected = run("1");
        assert!(expected.code <= 1, "{}{}", expected.output, expected.error);
        if let Known::Codes(codes) = known {
            let found: Vec<&str> = expected.output.split("error[").skip(1).map(|error| &error[..5]).collect();
            assert_eq!(found, codes, "{}", expected.output);
        }
        for threads in ["2", "8"] {
            assert_eq!(said(&run(threads)), said(&expected), "{threads} threads");
        }
    };
    let program = files.iter().map(|(_, text)| text.as_str()).collect::<String>();
    check_watched(check, &program)
}

/// Runs a check of `program` on a thread with the stack of the compiler's own, and gives why it did not pass.
fn check_watched<Check>(check: Check, program: &str) -> Result<(), String>
where
    Check: Fn(usize) + Send + Sync + 'static,
{
    let clock = Platform::real().clock;
    let ended = watched_run(Arc::new(check), 0, 1, clock.as_ref(), SCOPE_CHECK_NS_LIMIT).expect("a thread starts");
    if ended.hang.is_some() {
        return Err(format!("it does not end:\n{program}"));
    }
    match ended.panics.first() {
        Some(panic) => Err(format!("{}\n{program}", panic.message)),
        None => Ok(()),
    }
}

/// More evaluations need each other than one evaluation stands in, so that the one which takes all a body needs first
/// runs a value of an import while the body that needs the import is looked at: a circle through the body, which each
/// further scope would lead one evaluation deeper into.
#[test]
fn a_circle_through_a_body_and_the_arguments_it_needs_ends() {
    let files = [
        (
            "main.nl",
            "scope main;
const s1 := scope \"pool\"(.{ n = (if s0.f() == 0 { 2 } else { s0.over(true) }), k = (m + 1) });
",
        ),
        ("ring.nl", "scope ring(n: u64 = 4, k: u64 = v) requires within() < 90;\n"),
        (
            "pool.nl",
            "scope pool(n: u64 = 0, k: u64 = v) requires w < 9;
const s0 := scope \"ring\"(.{ n = w, k = (if 3 == 3 { s0.v } else { s1.v }) });
const s1 := scope \"pool\"(.{ k = (k + 1) });
pub const v: u64 = ((n % 3) % 3);
pub const w: u64 = s0.read();
",
        ),
    ];
    let files = files.map(|(name, text)| (name.to_owned(), text.to_owned()));
    let codes = &["N0008", "N0008", "N0008", "N0041", "N0050", "N0008", "N0008"];
    scopes_check("nested_circle", &files, Known::Codes(codes)).unwrap_or_else(|error| panic!("{error}"));
}

/// A constant whose value is computed from what an import gives needs that import before its type is known to hold it,
/// so that one is evaluated first and not within the check that needs it, however many clauses lead to the next one.
#[test]
fn a_value_that_an_import_gives_is_evaluated_before_what_needs_it() {
    let files = [
        ("main.nl", "scope main;\nconst arc := scope \"arc\";\n"),
        (
            "arc.nl",
            "scope arc(n: u64 = 1) requires g();
const g := fn() -> b8 { const bow := scope \"bow\"(.{ n = n + 1 }); return bow.v < 9000; };
pub const v: u64 = n;
",
        ),
        (
            "bow.nl",
            "scope bow(n: u64 = 0);\nconst arc := scope \"arc\"(.{ n = n });\npub const v: u64 = (arc.v) % 50;\n",
        ),
    ];
    let files = files.map(|(name, text)| (name.to_owned(), text.to_owned()));
    scopes_check("nested_clauses", &files, Known::Codes(&["N0050"])).unwrap_or_else(|error| panic!("{error}"));
}

/// Programs whose scopes take arguments from each other, R-229: whatever needs whatever, the check ends without an
/// internal error and says the same on every count of threads.
#[test]
fn scopes_that_read_each_other_under_arguments_end_alike_on_every_count_of_threads() {
    let name = "check_ahead::scopes_that_read_each_other_under_arguments_end_alike_on_every_count_of_threads";
    seeded_run(&SeededTest::new("frontend", name, 300), |seed| {
        let mut random = Random::from_seed(seed);
        let parameters = 1 + random.below(3) as usize;
        let mut files = SCOPES.map(|name| (format!("{name}.nl"), scope_draw(&mut random, name, parameters))).to_vec();
        files.push(("main.nl".to_owned(), main_draw(&mut random, parameters)));
        scopes_check(&format!("threads_scopes_{}", seed.0), &files, Known::Nothing)
    });
}

/// The text of `main.nl` over the files of `SCOPES`.
fn main_draw(random: &mut Random, parameters: usize) -> String {
    let readable = Readable { own: &["m"], imports: 1 + random.below(3) };
    let imports = imports_draw(random, readable, parameters);
    let read = number_draw(random, readable, 2);
    format!(
        "scope main;\n\nconst m: u64 = 2;\n{imports}const read: u64 = {read};\n\
         const main := fn() {{\n    let last := s0.f() + s0.g() + s0.over(true) + s0.read() + read;\n}};\n"
    )
}

/// Every error of a program, each place of it with its file: what an edited database and a new one are compared by.
fn errors_shown(database: &Database) -> Vec<String> {
    let mut shown = Vec::new();
    for &file in database.files() {
        for error in database.file_check_diagnostics(file) {
            let place = |label: &Label| {
                let path = database.path(database.diagnostic_file(file, label.span.file)).display();
                format!(" | {path}:{}..{} {}", label.span.start, label.span.end, label.text)
            };
            let places: String = error.labels.iter().map(place).collect();
            shown.push(format!("{} {} {:?}{places}", error.code, error.message, error.notes));
        }
    }
    shown
}

/// One text of each file of `SESSION_FILES`.
type Texts = [String; 3];

const SESSION_FILES: [&str; 3] = ["/project/main.nl", "/project/ring.nl", "/project/pool.nl"];
/// What keeps each file in the program, whatever an edit takes from it.
const SESSION_IMPORTS: &str = "const held_ring := scope \"ring\";\nconst held_pool := scope \"pool\";\n";

fn session_load(texts: &Texts) -> Loaded {
    let files: Vec<(&str, &str)> = SESSION_FILES.into_iter().zip(texts.iter().map(String::as_str)).collect();
    query::program(&files)
}

/// Files of `SESSION_FILES` and the edits made to them, each the place of a file and its new text.
#[derive(Clone)]
struct Session {
    texts: Texts,
    edits: Vec<(usize, String)>,
}

/// Makes each edit in one database, whose files are first asked in reverse, as other threads may. It then says what a new
/// one says of the same texts, unless it says itself that it may not. A build with the assertions on has salsa check what
/// each query says it read.
fn session_check(session: Session) -> Result<(), String> {
    let program = session.texts.iter().chain(session.edits.iter().map(|(_, text)| text)).cloned().collect::<String>();
    let check = move |_| {
        let mut texts = session.texts.clone();
        let mut loaded = session_load(&texts);
        errors_shown(&loaded.database);
        for (file, text) in &session.edits {
            texts[*file] = text.clone();
            let edited = SourceText::read(text.as_bytes().to_vec());
            loaded.database.apply_edit(&[PathBuf::from(SESSION_FILES[*file])], vec![edited]);
            for &file in loaded.database.files().iter().rev() {
                loaded.database.file_check_diagnostics(file);
            }
            let mut found = errors_shown(&loaded.database);
            if loaded.database.may_follow_order() {
                found = errors_shown(&loaded.unasked().database);
            }
            let expected = errors_shown(&session_load(&texts).database);
            assert_eq!(found, expected, "after an edit of {} to\n{}", SESSION_FILES[*file], texts.concat());
        }
    };
    check_watched(check, &program)
}

/// A text of a file of `SESSION_FILES`.
fn session_draw(random: &mut Random, file: usize, parameters: usize) -> String {
    match file {
        0 => format!("{}{SESSION_IMPORTS}", main_draw(random, parameters)),
        _ => scope_draw(random, SCOPES[file - 1], parameters),
    }
}

/// A check that met a circle is followed by one that meets none and gives the same nothing.
#[test]
fn an_edit_that_takes_a_scope_off_a_circle_leaves_no_answer_of_it() {
    let main = format!("scope main;\n{SESSION_IMPORTS}const zb := scope \"pool\";\n");
    let texts = [main.clone(), "scope ring(n: u64 = 1);\n".to_owned(), "scope pool(n: u64 = 1);\n".to_owned()];
    let pool = "scope pool(n: u64 = s1.v);
const s1 := scope \"ring\";
const .{ v as bd } := scope \"pool\"(.{ n = v });
pub const v: u64 = ((if 2 == 2 { bd } else { s1.v }) + 1);
";
    let ring = "scope ring(n: u64 = 1);
const s1 := scope \"pool\"(.{ n = v });
pub const v: u64 = s1.v;
";
    let edits = vec![(2, pool.to_owned()), (0, format!("{main}\n")), (1, ring.to_owned())];
    session_check(Session { texts, edits }).unwrap_or_else(|error| panic!("{error}"));
}

/// The clause of `ring` keeps no error of the circle that the edit of `pool` ends, though all it reads stayed equal.
#[test]
fn an_edit_that_ends_a_circle_ends_its_error() {
    let main = format!("scope main;\nconst s1 := scope \"ring\"(.{{ }});\n{SESSION_IMPORTS}");
    let ring = "scope ring(n: u64 = 1) requires f() < 9;
const s0 := scope \"pool\"(.{ n = 1 });
pub const f := fn() -> u64 { return s0.w; };
";
    let pool = "scope pool(n: u64 = 1) requires s0.over1 < 9;\nconst s0 := scope \"ring\"(.{ });\n";
    let texts = [main, ring.to_owned(), pool.to_owned()];
    let edits = vec![(2, "scope pool(n: u64 = 0);\n".to_owned())];
    session_check(Session { texts, edits }).unwrap_or_else(|error| panic!("{error}"));
}

/// A count that needs itself has the same nothing after each edit, by whichever way its evaluation came to know it.
#[test]
fn a_count_that_followed_from_known_ones_is_read_again_after_an_edit() {
    let main = format!("scope main;\n{SESSION_IMPORTS}");
    let ring = "scope ring(n: u64 = 0) requires f() < 9;
pub const v: u64 = f();
pub const w: u64 = v;
pub const f := fn() -> u64 { return w; };
";
    let pool = "scope pool(n: u64 = 0);\nconst s0 := scope \"ring\"(.{ n = w });\npub const w := 4;\n";
    let pool_with_clause = "scope pool(n: u64 = 4) requires over(true) < 9;
const s0 := scope \"pool\"(.{ });
const s1 := scope \"ring\"(.{ n = n });
pub const over := fn(value: $V) -> u64 { return s1.w; };
pub const T := struct { items: u8[s1.v]; };
";
    let texts = [main.clone(), ring.to_owned(), pool.to_owned()];
    let edits = vec![(2, pool_with_clause.to_owned()), (0, format!("{main}}};\n"))];
    session_check(Session { texts, edits }).unwrap_or_else(|error| panic!("{error}"));
}

/// The clause of `ring` runs a body whose import leads back to the same clause, through as many scopes as `period`.
fn ring_of_period(period: usize) -> String {
    format!(
        "scope ring(n: u64 = 1) requires g();
const g := fn() -> b8 {{ const q := scope \"ring\"(.{{ n = n % {period} + 1 }}); return q.v < 9000; }};
pub const v: u64 = n;
"
    )
}

/// Another import into a circle that stays as it was says what the first one says.
#[test]
fn an_edit_that_leads_into_a_circle_elsewhere_has_its_error() {
    for period in [3, 7, 9, 50] {
        for [before, after] in [[300, 20], [2, 3], [20, 300]] {
            let main =
                |set: usize| format!("scope main;\n{SESSION_IMPORTS}const a := scope \"ring\"(.{{ n = {set} }});\n");
            let texts = [main(before), ring_of_period(period), "scope pool;\n".to_owned()];
            let edits = vec![(0, main(after)), (0, format!("{}\n", main(after))), (0, main(before))];
            session_check(Session { texts, edits })
                .unwrap_or_else(|error| panic!("{before} to {after} round {period}: {error}"));
        }
    }
}

/// A mistake that has nothing to do with a circle leaves what the circle says as it goes.
#[test]
fn an_edit_beside_a_circle_leaves_its_error() {
    let ring = "scope ring(n: u64 = 0, k: u64 = n + 1) requires g();
const s := scope \"ring\"(.{ n = n + 1, k = k });
const g := fn() -> b8 { const q := scope \"ring\"(.{ n = n % 7 + 1 }); return q.v < 9000; };
pub const v: u64 = n;
";
    let main = format!("scope main;\n{SESSION_IMPORTS}");
    let texts = [format!("{main}const z: b8 = a.v;\n"), ring.to_owned(), "scope pool;\n".to_owned()];
    session_check(Session { texts, edits: vec![(0, main)] }).unwrap_or_else(|error| panic!("{error}"));
}

/// The texts a session begins with and its edits: each writes a file anew or puts back a text it had before.
fn session_drawn(random: &mut Random) -> Session {
    const EDITS: usize = 6;
    let parameters = 1 + random.below(3) as usize;
    let mut now: Texts = [0, 1, 2].map(|file| session_draw(random, file, parameters));
    let mut other: Texts = [0, 1, 2].map(|file| session_draw(random, file, parameters));
    let texts = now.clone();
    let edit = |_| {
        let file = random.below(3) as usize;
        if random.below(3) == 0 {
            other[file] = session_draw(random, file, parameters);
        }
        std::mem::swap(&mut now[file], &mut other[file]);
        (file, now[file].clone())
    };
    Session { texts, edits: (0..EDITS).map(edit).collect() }
}

/// Seeds whose edits make a circle that the first check after them meets at another member than a new check does, or a
/// scope without an end that it finds at another import.
#[test]
fn an_edit_that_makes_a_circle_has_the_errors_of_a_new_check() {
    for seed in [92, 299, 1254, 2622] {
        let checked = session_check(session_drawn(&mut Random::from_seed(Seed(seed))));
        checked.unwrap_or_else(|error| panic!("{seed}: {error}"));
    }
}

/// The same over edits that nothing but a seed chose.
#[test]
fn every_edit_of_scopes_under_arguments_leaves_what_a_new_check_says() {
    let name = "check_ahead::every_edit_of_scopes_under_arguments_leaves_what_a_new_check_says";
    seeded_run(&SeededTest::new("frontend", name, 60), |seed| {
        session_check(session_drawn(&mut Random::from_seed(seed)))
    });
}

/// The files of a session over `SESSION_FILES` that has a second root before them, in the order of their paths.
const SERVED: [&str; 4] = ["first.nl", "main.nl", "pool.nl", "ring.nl"];

/// The errors of each file of `SERVED`, sorted.
type ErrorsServed = [Vec<String>; 4];

fn served_uri(name: &str) -> String {
    format!("file:///project/{name}")
}

/// What a new check of each root says of the files that the server publishes for it: `first.nl` holds all but `main.nl`.
fn errors_checked(first: &str, texts: &Texts) -> ErrorsServed {
    let [main, ring, pool] = texts;
    let of_root = |root: (&str, &str)| {
        let loaded = query::program(&[root, ("/project/ring.nl", ring), ("/project/pool.nl", pool)]);
        let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for &file in loaded.database.files() {
            let found = loaded.database.file_check_diagnostics(file);
            let mut lines: Vec<String> =
                found.iter().map(|error| format!("{} {}", error.code, error.message)).collect();
            lines.sort();
            errors.insert(loaded.database.path(file).display().to_string(), lines);
        }
        errors
    };
    let mut of_first = of_root(("/project/first.nl", first));
    let mut of_main = of_root(("/project/main.nl", main));
    SERVED.map(|name| {
        let errors = if name == "main.nl" { &mut of_main } else { &mut of_first };
        errors.remove(&format!("/project/{name}")).unwrap_or_default()
    })
}

/// A client opens every file of `SERVED` and makes the edits, with requests after each in the order that `seed` draws,
/// as it does the order of the server's jobs. After each edit the server shows what `errors_checked` has.
fn server_check(session: Session, seed: Seed) -> Result<(), String> {
    let program = session.texts.iter().chain(session.edits.iter().map(|(_, text)| text)).cloned().collect::<String>();
    let check = move |_| {
        let mut random = Random::from_seed(seed);
        let platform = platform_with_std(seed);
        let written = platform.files.write(Path::new("/project/build.nl"), b"scope build;\n");
        written.expect("the file writes");
        let first = format!("scope first;\n{SESSION_IMPORTS}");
        let mut texts = session.texts.clone();
        let [main, ring, pool] = &texts;
        let mut script = Script::new();
        for (name, text) in [("ring.nl", ring), ("main.nl", main), ("first.nl", &first), ("pool.nl", pool)] {
            script.open(&served_uri(name), 1, text);
        }
        let mut states = vec![(script.symbols(&served_uri("main.nl")), texts.clone())];
        for (version, (file, text)) in (2..).zip(&session.edits) {
            let uri = format!("file://{}", SESSION_FILES[*file]);
            script.edit(&uri, version, &texts[*file], text);
            texts[*file].clone_from(text);
            states.push((script.symbols(&uri), texts.clone()));
            let asked = served_uri(SERVED[random.below(4) as usize]);
            match random.below(4) {
                0 => script.actions(&asked),
                1 => script.hints(&asked),
                2 => script.semantic_tokens(&asked),
                _ => continue,
            };
        }
        let transcript = script.run(&platform, seed);
        let mut shown: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut states = states.into_iter().peekable();
        for message in &transcript.messages {
            match message {
                Message::Notification(sent) => {
                    let Some(uri) = sent.params["uri"].as_str() else { continue };
                    let words = |error: &Value| {
                        let word = |key: &str| error[key].as_str().unwrap_or_default().to_owned();
                        format!("{} {}", word("code"), word("message"))
                    };
                    let found = sent.params["diagnostics"].as_array().into_iter().flatten().map(words);
                    let mut found: Vec<String> = found.collect();
                    found.sort();
                    shown.insert(uri.to_owned(), found);
                }
                Message::Response(answer) => {
                    let Some((_, texts)) = states.next_if(|(mark, _)| answer.id == (*mark).into()) else { continue };
                    let found = SERVED.map(|name| shown.get(&served_uri(name)).cloned().unwrap_or_default());
                    assert_eq!(found, errors_checked(&first, &texts), "of\n{}", texts.concat());
                }
                Message::Request(_) => {}
            }
        }
        assert!(states.next().is_none(), "each request is answered");
    };
    check_watched(check, &program)
}

/// Two programs of one server that share files, R-081: whichever asked first for what, each shows what its own new check
/// says, after every edit.
#[test]
fn every_edit_of_files_that_two_programs_share_leaves_what_new_checks_say() {
    let name = "check_ahead::every_edit_of_files_that_two_programs_share_leaves_what_new_checks_say";
    seeded_run(&SeededTest::new("frontend", name, 40), |seed| {
        server_check(session_drawn(&mut Random::from_seed(seed)), seed)
    });
}

/// How many scopes an import leads to, around the bounds that `ScopesMade` and `ScopeTable` hold.
const COUNTS: [usize; 8] = [3, 200, 255, 256, 257, 300, 513, 600];

/// A session over scopes of `pool` that count down below `ring`, which only the type of a parameter or its default reads
/// in most: each edit draws another count or leaves the scopes as they are.
fn counts_drawn(random: &mut Random) -> Session {
    let reading = ["t: u8[h] = .{}", "t: u64 = c.w"][random.below(2) as usize];
    let ring = format!(
        "scope ring(n: u64 = 0, {reading}, j: u64 = 0);
const c := scope \"pool\"(.{{ n = if j == 5 {{ 0 }} else {{ n }} }});
const h: u64 = c.w;
pub const w: u64 = c.w;
"
    );
    let pool = "scope pool(n: u64 = 0);
const s := scope \"pool\"(.{ n = if n == 0 { 0 } else { n - 1 } });
pub const w: u64 = if n == 0 { 1 } else { s.w };
";
    let main = |random: &mut Random| {
        let mut text = format!("scope main;\n{SESSION_IMPORTS}");
        for index in 0..1 + random.below(2) {
            let count = COUNTS[random.below(COUNTS.len() as u64) as usize];
            let last = [4, 5][random.below(2) as usize];
            text.push_str(&format!(
                "const a{index} := scope \"ring\"(.{{ n = {count}, j = {last} }});\nconst z{index}: u64 = a{index}.w;\n"
            ));
        }
        text
    };
    let mut now: Texts = [main(random), ring, pool.to_owned()];
    let texts = now.clone();
    let edit = |_| {
        let file = random.below(3) as usize;
        if file == 0 && random.below(2) == 0 {
            now[0] = main(random);
        } else {
            now[file].push_str(&format!("const last_{}: u64 = 1;\n", now[file].len()));
        }
        (file, now[file].clone())
    };
    Session { texts, edits: (0..4).map(edit).collect() }
}

/// An import whose scopes meet a bound has its error, and one whose scopes do not has none, whatever stood there before.
#[test]
fn every_edit_of_scopes_around_a_bound_leaves_what_new_checks_say() {
    let name = "check_ahead::every_edit_of_scopes_around_a_bound_leaves_what_new_checks_say";
    seeded_run(&SeededTest::new("frontend", name, 12), |seed| {
        server_check(counts_drawn(&mut Random::from_seed(seed)), seed)
    });
}

/// What an import of `main.nl` sets, and the errors of the program, which is right where there is none.
struct Import {
    scope: &'static str,
    set: &'static str,
    errors: &'static [&'static str],
}

const IMPORTS: [Import; 7] = [
    Import { scope: "ring", set: "n = 2", errors: &[] },
    Import { scope: "grow", set: "n = 2", errors: &["N0050"] },
    Import { scope: "ring", set: "n = true", errors: &["N0009"] },
    Import { scope: "ring", set: "other = 2", errors: &["N0020"] },
    Import { scope: "ring", set: "n = 60", errors: &["N0012"] },
    Import { scope: "ring", set: "n = wrong.v", errors: &["N0041"] },
    Import { scope: "one", set: "n = 3", errors: &["N0030"] },
];

const ONE: &str = "scope one(n: u64 = 1);\n@single\n\npub const v: u64 = n;\n";
const GROW: &str = "scope grow(n: u64 = 1);\n\nconst down := scope \"ring\"(.{ n = n % 40 });\n\
    const up := scope \"grow\"(.{ n = n + 1 });\npub const v: u64 = down.v;\n";

/// A file that counts its first parameter down through its import, and hands on some of the others.
fn counting_draw(random: &mut Random, name: &str, parameters: usize) -> String {
    let others = &PARAMETERS[1..parameters];
    let line: String = others.iter().map(|other| format!(", {other}: u64 = {}", random.below(4))).collect();
    let handed: String =
        others.iter().filter(|_| random.below(2) == 0).map(|other| format!(", {other} = {other}")).collect();
    let scope = SCOPES[random.below(2) as usize];
    let import = format!("scope \"{scope}\"(.{{ n = if n == 0 {{ 0 }} else {{ n - 1 }}{handed} }})");
    let (binding, below) = match random.below(2) {
        0 => ("const s", "s.v"),
        _ => ("const .{ v as below }", "below"),
    };
    let sum: String = others.iter().map(|other| format!(" + {other}")).collect();
    format!(
        "scope {name}(n: u64 = {}{line}) requires n < 50;\n\n{binding} := {import};\n\
         const twice := fn(value: $T) -> T {{ return value * 2 % 1000; }};\n\
         pub const v: u64 = if n == 0 {{ 1{sum} }} else {{ twice({below}) + 1 }};\n",
        random.below(40)
    )
}

/// A mistake in an import is one error, whatever else the program's scopes give each other, and none is no error.
#[test]
fn one_mistake_among_scopes_under_arguments_is_one_error() {
    let name = "check_ahead::one_mistake_among_scopes_under_arguments_is_one_error";
    seeded_run(&SeededTest::new("frontend", name, 200), |seed| {
        let mut random = Random::from_seed(seed);
        let parameters = 1 + random.below(3) as usize;
        let mut files =
            SCOPES.map(|name| (format!("{name}.nl"), counting_draw(&mut random, name, parameters))).to_vec();
        let Import { scope, set, errors } = IMPORTS[random.below(IMPORTS.len() as u64) as usize];
        let text = format!(
            "scope main;\n\nconst right := scope \"{scope}\"(.{{ n = 5 }});\n\
             const wrong := scope \"{scope}\"(.{{ {set} }});\nconst read: u64 = right.v;\n\
             const main := fn() {{\n    let last := read;\n}};\n"
        );
        files.push(("main.nl".to_owned(), text));
        files.extend([("one.nl".to_owned(), ONE.to_owned()), ("grow.nl".to_owned(), GROW.to_owned())]);
        scopes_check(&format!("threads_mistake_{}", seed.0), &files, Known::Codes(errors))
    });
}

/// After a circle the program is checked in a second database, which has to hold all that the load gave the first: a
/// directory's scope, an embedded file, an import that names nothing and the files of each round.
#[test]
fn a_program_with_a_circle_keeps_its_directories_embedded_files_and_refused_imports() {
    let main = format!(
        "scope main;\n\nconst file := scope \"std/file\";\nconst parts := scope \"parts\";\n\
         const lost := scope \"lost\";\nconst TEXT := file.embed(\"text.txt\");\n{CIRCLE}\
         const main := fn() {{\n    let wrong: b8 = parts.wing.WINGS;\n    let text: b8 = TEXT[0];\n}};\n"
    );
    let wing = format!("scope wing;\n\npub const WINGS: u64 = 2;\n{WRONG}");
    let files = [("main.nl", main), ("parts/wing.nl", wing), ("text.txt", "four".to_owned())];
    let main = program_write("threads_reload", &files.map(|(name, text)| (name.to_owned(), text)));
    let run =
        |threads: &str| nya_run(&Platform::real(), &["check", &main, "-format", "short", "-compiler_threads", threads]);
    let expected = run("1");
    for (code, count) in [("N0041", 1), ("N0007", 1), ("N0009", 3)] {
        assert_eq!(expected.output.matches(code).count(), count, "{code}: {}{}", expected.output, expected.error);
    }
    for threads in THREADS {
        assert_eq!(said(&run(threads)), said(&expected), "{threads} threads");
    }
}

/// The simulated executor asks ahead too, in the order that its seed draws, and never gives the one-thread order.
#[test]
fn a_check_under_every_seed_says_what_one_thread_says() {
    for (index, extras) in PROGRAMS.iter().enumerate() {
        let files = program(extras);
        let main = program_write(&format!("seeds_{index}"), &files);
        let expected = nya_run(&Platform::real(), &["check", &main, "-compiler_threads", "1", "-format", "short"]);
        let directory = main.trim_end_matches("main.nl");
        let platform = platform_with_std(Seed(0));
        for (name, text) in &files {
            platform.files.write(&Path::new("/project").join(name), text.as_bytes()).expect("the file writes");
        }
        let lines = |text: &str| -> Vec<String> {
            let is_said = |line: &&str| line.contains("error[") || line.contains("not supported");
            // The two platforms hold the project in different directories.
            text.lines().filter(is_said).map(|line| line[line.find("/project/").unwrap_or(0)..].to_owned()).collect()
        };
        for seed in SEEDS {
            let ended = nya_run(&platform, &["check", crate::SOURCE_PATH, "-compiler_seed", seed, "-format", "short"]);
            assert_eq!(ended.code, expected.code, "seed {seed}: {extras:?}: {}", ended.error);
            assert_eq!(
                lines(&ended.output),
                lines(&expected.output.replace(directory, "/project/")),
                "seed {seed}: {extras:?}"
            );
            assert_eq!(
                lines(&ended.error),
                lines(&expected.error.replace(directory, "/project/")),
                "seed {seed}: {extras:?}"
            );
        }
    }
}

/// A panic on another thread, in one of many bodies or in the lowering, ends the run as it ends that of one thread.
#[test]
fn a_panic_on_several_threads_ends_the_run_as_on_one() {
    let main = program_write("threads_panic", &program(&["", WRONG]));
    let clean = program_write("threads_panic_clean", &program(&[]));
    for (main, probe) in [
        (&main, "body_check"),
        (&main, "live_body"),
        (&main, "scope_diagnostics"),
        (&main, "constant_value"),
        (&main, "file_constants_failed"),
        (&clean, "function_code"),
        (&clean, "lower"),
    ] {
        let run = |threads: &str| {
            let line = ["check", main, "-compiler_threads", threads, "-format", "short", "-compiler_fault", probe];
            let ended = nya_run(&Platform::real(), &line);
            // The report's path and the replay line name the run.
            let message = ended.error.lines().next().unwrap_or_default().to_owned();
            (ended.code, ended.output, message)
        };
        let expected = run("1");
        assert_eq!(expected.0, 4, "{probe}: {expected:?}");
        for threads in THREADS {
            assert_eq!(run(threads), expected, "{probe} on {threads} threads");
        }
    }
}

fn time_of(event: &Value) -> f64 {
    event["ts"].as_f64().unwrap_or_default()
}

/// How often two threads were inside a span of `name` at the same time, by the trace of a run.
fn overlaps(events: &[Value], name: &str) -> usize {
    let mut open: BTreeMap<u64, u32> = BTreeMap::new();
    let mut found = 0;
    for event in events.iter().filter(|event| event["name"] == name) {
        let thread = event["tid"].as_u64().expect("an event names its thread");
        match event["ph"].as_str() {
            Some("B") => {
                *open.entry(thread).or_default() += 1;
                found += usize::from(open.len() > 1);
            }
            Some("E") => {
                let depth = open.get_mut(&thread).expect("a span ends after it began");
                *depth -= 1;
                if *depth == 0 {
                    open.remove(&thread);
                }
            }
            _ => {}
        }
    }
    found
}

/// A loaded machine may run one worker after the other, so a run without an overlap is tried again.
#[test]
fn bodies_reports_and_lowerings_run_on_several_threads_at_once() {
    const TRIES: usize = 20;
    let main = program_write("threads_overlap", &program(&[]));
    let trace = Path::new(&main).with_file_name("trace.json");
    let line = ["check", &main, "-compiler_threads", "8", "-compiler_trace", crate::word(&trace)];
    let mut missing = vec!["body_check", "file_constants_failed", "function_code"];
    for _ in 0..TRIES {
        let ended = nya_run(&Platform::real(), &line);
        assert_eq!(ended.code, 0, "{}{}", ended.output, ended.error);
        let text = Platform::real().files.read(&trace).expect("the trace is written");
        let trace: Value = serde_json::from_slice(&text).expect("the trace is JSON");
        let mut events = trace["traceEvents"].as_array().or(trace.as_array()).expect("a list of events").clone();
        events.sort_by(|left, right| time_of(left).total_cmp(&time_of(right)));
        missing.retain(|name| overlaps(&events, name) == 0);
        if missing.is_empty() {
            return;
        }
    }
    panic!("no two threads were inside {missing:?} at once in {TRIES} runs");
}

/// No call reaches the generic function, so only the report of its file folds its chain, which waits for a mistake of
/// `std/`: that is said in whichever order the program is asked.
#[test]
fn a_mistake_of_std_that_only_the_chain_of_an_unreached_function_reads_is_said_in_every_order() {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(crate::check::STD_PATH).join("io.nl");
    let mut text = String::from_utf8(platform.files.read(&path).expect("std/io reads")).expect("std/io is UTF-8");
    text.push_str(
        "\npub const Held := struct {\n    word: u64;\n};\n\npub const Held.(_ in _) := fn(value: u64, held: Held) -> b8 \
         {\n    return value == held.word;\n};\n",
    );
    platform.files.write(&path, text.as_bytes()).expect("the file writes");
    let main = "scope main;\n\nconst io := scope \"std/io\";\n\nconst unreached := fn(held: $T) {\n    \
                let given := 1 + 2 in held;\n};\nconst main := fn() {};\n";
    platform.files.write(Path::new(crate::SOURCE_PATH), main.as_bytes()).expect("the file writes");
    let run =
        |flags: &[&str]| nya_run(&platform, &[&["check", crate::SOURCE_PATH, "-format", "short"], flags].concat());
    let expected = run(&["-compiler_threads", "1"]);
    assert_eq!(expected.output.matches("error[N0024]").count(), 1, "{}{}", expected.output, expected.error);
    for seed in SEEDS {
        assert_eq!(said(&run(&["-compiler_seed", seed])), said(&expected), "seed {seed}");
    }
}

/// `fill` holds two arrays of 100 MB at once.
const LARGE: &str = "scope large;\n\nconst meta := scope \"std/meta\";\n\npub const fill := fn(seed: u64) -> u64 {\n    \
    let mut held := meta.default(u8[100000000]);\n    let mut copied := held;\n    held[seed] = 2;\n    \
    return u64.(held[seed]);\n};\n";

/// A program of files that each hold what `text` gives for its number.
fn large_program<Text>(file_count: usize, text: Text) -> Vec<(String, String)>
where
    Text: Fn(usize) -> String,
{
    const IMPORT_LARGE: &str = "const large := scope \"large\";\n";
    let mut files = vec![("large.nl".to_owned(), LARGE.to_owned())];
    let mut main = format!("scope main;\n\n{IMPORT_LARGE}");
    for index in 0..file_count {
        main.push_str(&format!("const part_{index} := scope \"part_{index}\";\n"));
        files.push((format!("part_{index}.nl"), format!("scope part_{index};\n\n{IMPORT_LARGE}{}", text(index))));
    }
    main.push_str("\nconst main := fn() {};\n");
    files.push(("main.nl".to_owned(), main));
    files
}

/// Checks a program at each count of threads: it says what one thread says, and its evaluations hold at most half as
/// many bytes more at once.
fn large_evaluations_check<Text>(case: &str, text: Text, code: u8)
where
    Text: Fn(usize) -> String,
{
    let main = program_write(case, &large_program(6, text));
    let run = |threads: &str| {
        let metered = MeterRun::begin();
        let ended = nya_run(&Platform::real(), &["check", &main, "-compiler_threads", threads, "-format", "short"]);
        (ended, metered.bytes_held_peak(Owner::Constants))
    };
    let (expected, bytes) = run("1");
    assert_eq!(expected.code, code, "{}{}", expected.output, expected.error);
    assert!(bytes > 200_000_000, "one thread holds an evaluation's arrays, not {bytes} bytes: {}", expected.output);
    for threads in THREADS {
        let (ended, bytes_here) = run(threads);
        assert_eq!(said(&ended), said(&expected), "{threads} threads");
        assert!(bytes_here < bytes + bytes / 2, "{bytes_here} bytes on {threads} threads, {bytes} on one");
    }
}

/// The constants of one level are evaluated ahead, those of the next read them.
#[test]
fn one_large_constant_is_evaluated_at_a_time() {
    let text = |index: usize| {
        format!("const HELD: u64 = large.fill({index});\nconst READS: u64 = HELD + large.fill({index});\n")
    };
    large_evaluations_check("threads_large", text, 0);
}

/// No constant of a circle is evaluated ahead, so the files' reports evaluate them.
#[test]
fn one_large_constant_of_a_circle_is_evaluated_at_a_time() {
    let text = |_: usize| {
        "const FIRST: u64 = large.fill(1) + second();\nconst second := fn() -> u64 {\n    return SECOND;\n};\nconst SECOND: u64 = FIRST;\n".to_owned()
    };
    large_evaluations_check("threads_large_circle", text, 1);
}

/// A count in a signature is evaluated as the bodies are checked ahead.
#[test]
fn one_large_count_is_evaluated_at_a_time() {
    let text = |_: usize| {
        "const COUNT: u64 = large.fill(1);\nconst takes := fn(values: u8[COUNT]) -> u8 {\n    return values[0];\n};\n"
            .to_owned()
    };
    large_evaluations_check("threads_large_count", text, 0);
}
