//! What ends a check that finds more than one thing to say, R-142: which form of a later phase is said where a program
//! holds several, what a form or a crash leaves of the errors before it, and what of all this a function that nothing
//! reaches says. The answer is the program's own: neither the threads nor the order of their work choose it.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use crate::check::platform_with_std;

/// The words of a check on one thread and on eight, which the real platform runs.
const THREADS: &[&str] = &["1", "8"];
/// The orders of the jobs that the simulated platform runs.
const SEEDS: &[&str] = &["1", "2", "3", "4"];

/// A body with a character literal, which P3 brings.
const WAITS_FOR_P3: &str = "const halves := fn() {\n    let half: f16 = 0.5;\n};\n";
/// A body that compares two structs, which P6 brings.
const WAITS_FOR_P6: &str = "const Point := struct {\n    x: u32;\n};\n\nconst equals := fn(a: Point, b: Point) -> b8 {\n    return a == b;\n};\n";
/// A body whose lowering waits for P7 and whose check does not.
const LOWERING_WAITS_FOR_P7: &str = "const traps := fn() {\n    meta.trap(.assert, \"no\");\n};\n";
/// A body whose values take more of the stack than a function may.
const FRAME_TOO_LARGE: &str = "const framed := fn(value: u64[300000000]) {\n    let mut held := value;\n};\n";
/// A body with an error of the check.
const WRONG: &str = "const wrong := fn() -> u32 {\n    return true;\n};\n";

pub struct Ended {
    pub code: u8,
    pub output: String,
    pub error: String,
}

impl Ended {
    /// One line names the phase, and with it the form and its place where one is known.
    #[track_caller]
    fn refused(&self, command: &str, phase: &str, case: &str) {
        let said = self.error.split_once(", `").map_or(self.error.trim_end(), |(phase, _)| phase);
        let expected = format!("nya {command}: not supported yet: {phase}");
        assert_eq!((self.code, said, self.output.as_str()), (2, expected.as_str(), ""), "{case}");
        assert_eq!(self.error.lines().count(), 1, "{case}: {}", self.error);
    }
}

/// Runs `nya` over `words` in this process.
pub fn nya_run(platform: &Platform, words: &[&str]) -> Ended {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let code = cli::run(&arguments, &platform);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("nya writes UTF-8");
    Ended { code, output: text(console.output()), error: text(console.error()) }
}

/// `nya check` of `main.nl` among `files`, under each order of the simulated jobs and on real threads, with `flags`.
fn checks_of(case: &str, files: &[(&str, &str)], flags: &[&str]) -> Vec<Ended> {
    let mut ended = Vec::new();
    let simulated = platform_with_std(Seed(0));
    for (name, text) in files {
        let path = Path::new("/project").join(name);
        simulated.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
    }
    for seed in SEEDS {
        let line = [&["check", crate::SOURCE_PATH, "-compiler_seed", seed], flags].concat();
        ended.push(nya_run(&simulated, &line));
    }
    let real = Platform::real();
    let files: Vec<(&str, &[u8])> = files.iter().map(|&(name, text)| (name, text.as_bytes())).collect();
    let main = crate::case_write(&real, case, &files).join("main.nl");
    for threads in THREADS {
        let line = [&["check", crate::word(&main), "-compiler_threads", threads], flags].concat();
        ended.push(nya_run(&real, &line));
    }
    ended
}

#[track_caller]
fn check_refused(case: &str, files: &[(&str, &str)], phase: &str) {
    for ended in checks_of(case, files, &[]) {
        ended.refused("check", phase, &format!("{case}: {files:?}"));
    }
}

/// `main.nl` with `declarations`, importing the file `name` that holds `side`.
fn beside(name: &str, declarations: &str, side: &str) -> [(String, String); 2] {
    let main = format!("scope main;\n\nconst side := scope \"{name}\";\n\n{declarations}\nconst main := fn() {{}};\n");
    [("main.nl".to_owned(), main), (format!("{name}.nl"), format!("scope {name};\n\n{side}"))]
}

fn borrowed(files: &[(String, String); 2]) -> [(&str, &str); 2] {
    files.each_ref().map(|(name, text)| (name.as_str(), text.as_str()))
}

/// The first body of the first file, in the order of their paths, whichever file imports the other.
#[test]
fn the_form_said_is_the_first_body_s_of_the_first_file() {
    for (first, second, phase) in [(WAITS_FOR_P3, WAITS_FOR_P6, "P3"), (WAITS_FOR_P6, WAITS_FOR_P3, "P6")] {
        let one_file = format!("scope main;\n\n{first}\n{second}\nconst main := fn() {{}};\n");
        check_refused(&format!("refused_first_{phase}"), &[("main.nl", &one_file)], phase);
        let before = beside("early", second, first);
        check_refused(&format!("refused_before_{phase}"), &borrowed(&before), phase);
        let after = beside("side", first, second);
        check_refused(&format!("refused_after_{phase}"), &borrowed(&after), phase);
    }
}

/// A template that waits for one phase over a struct and for another over a string: the form said is that of the call
/// that stands first, in its file and among the files, and never the template's own place or another file's call.
#[test]
fn the_form_said_is_the_first_call_s_of_a_template() {
    const TEMPLATE: &str = "pub const Point := struct {\n    x: u32;\n};\n\n\
        pub const equals := fn(a: $T, b: T) -> b8 {\n    let same := a == b;\n    let half: f16 = 0.5;\n    return same;\n};\n";
    let strings = "    let strings := shared.equals(\"a\", \"a\");\n";
    let structs = "    let point := shared.Point.{ x = 1 };\n    let structs := shared.equals(point, point);\n";
    let shared = format!("scope shared;\n\n{TEMPLATE}");
    for (first, second, phase) in [(strings, structs, "P3"), (structs, strings, "P6")] {
        let import = "const shared := scope \"shared\";\n";
        let main = format!("scope main;\n\n{import}\nconst main := fn() {{\n{first}{second}}};\n");
        check_refused(&format!("instance_first_{phase}"), &[("main.nl", &main), ("shared.nl", &shared)], phase);

        let calls = |scope: &str, imports: &str, name: &str, body: &str| {
            format!("scope {scope};\n\n{imports}{import}\npub const {name} := fn() {{\n{body}}};\n")
        };
        let main = calls("main", "const early := scope \"early\";\n", "main", second);
        let files = [("early.nl", calls("early", "", "go", first)), ("main.nl", main)];
        let files = [(files[0].0, files[0].1.as_str()), (files[1].0, files[1].1.as_str()), ("shared.nl", &shared)];
        check_refused(&format!("instance_before_{phase}"), &files, phase);

        let main = calls("main", "const next := scope \"next\";\n", "main", first);
        let next = calls("next", "", "go", second);
        let files = [("main.nl", main.as_str()), ("next.nl", next.as_str()), ("shared.nl", shared.as_str())];
        check_refused(&format!("instance_after_{phase}"), &files, phase);
    }
}

/// An error anywhere is said and no form is, wherever the form stands.
#[test]
fn an_error_is_said_in_place_of_every_form() {
    for (name, own, side) in [
        ("early", WAITS_FOR_P3, WRONG),
        ("side", WAITS_FOR_P3, WRONG),
        ("early", WRONG, WAITS_FOR_P6),
        ("side", WRONG, WAITS_FOR_P6),
    ] {
        let files = beside(name, own, side);
        for ended in checks_of("error_beside_form", &borrowed(&files), &["-format", "short"]) {
            assert_eq!((ended.code, ended.error.as_str()), (1, ""), "{files:?}");
            assert_eq!(ended.output.matches("error[").count(), 1, "{}", ended.output);
            assert!(ended.output.contains("error[N0009]"), "{}", ended.output);
        }
    }
}

/// A file's errors are written before the next file is asked, so a crash in a later file loses none of them. The
/// `switch` is the one body that asks for the order of a union's variants.
#[test]
fn a_crash_behind_a_file_with_errors_comes_after_them() {
    const SWITCHES: &str = "const Choice := union { one: u32; two; };\n\n\
        const size := fn(choice: Choice) -> u32 {\n    switch choice {\n        \
        case .one(value): { return value; };\n        case .two: { return 2; };\n    }\n};\n";
    let platform = platform_with_std(Seed(0));
    for (name, own, side, errors) in
        [("side", WRONG, SWITCHES, 1), ("early", SWITCHES, WRONG, 1), ("side", SWITCHES, WRONG, 0)]
    {
        for (path, text) in beside(name, own, side) {
            platform.files.write(&Path::new("/project").join(path), text.as_bytes()).expect("the file writes");
        }
        for seed in SEEDS {
            let line = [
                "check",
                crate::SOURCE_PATH,
                "-format",
                "short",
                "-compiler_seed",
                seed,
                "-compiler_fault",
                "variant_order",
            ];
            let ended = nya_run(&platform, &line);
            assert_eq!(ended.code, 4, "{name}: {}{}", ended.output, ended.error);
            assert!(ended.error.contains("fault injected at probe variant_order"), "{}", ended.error);
            assert_eq!(ended.output.matches("error[N0009]").count(), errors, "{name}: {}", ended.output);
        }
    }
}

/// A function that nothing reaches is lowered by the check all the same: the form its lowering waits for is said before
/// a frame that is too large and before a missing `main`, wherever each stands, and the frame before the `main`.
#[test]
fn what_nothing_reaches_is_lowered_before_a_main_is_missed() {
    let platform = Platform::real();
    let both =
        [format!("{LOWERING_WAITS_FOR_P7}\n{FRAME_TOO_LARGE}"), format!("{FRAME_TOO_LARGE}\n{LOWERING_WAITS_FOR_P7}")];
    let unreached = [("P7", LOWERING_WAITS_FOR_P7), ("N0026", FRAME_TOO_LARGE), ("P7", &both[0]), ("P7", &both[1])];
    for (said, declarations) in unreached {
        for entry in ["main", "start"] {
            let source = format!(
                "scope main;\n\nconst meta := scope \"std/meta\";\n\n{declarations}\nconst {entry} := fn() {{}};\n"
            );
            let directory = crate::case_write(&platform, "nothing_reaches", &[("main.nl", source.as_bytes())]);
            let main = directory.join("main.nl");
            for command in ["check", "build"] {
                for threads in THREADS {
                    let ended = nya_run(&platform, &[command, crate::word(&main), "-compiler_threads", threads]);
                    if said == "P7" {
                        ended.refused(command, said, &source);
                        continue;
                    }
                    assert_eq!((ended.code, ended.error.as_str()), (1, ""), "nya {command}: {source}");
                    assert_eq!(ended.output.matches("error[").count(), 1, "{}", ended.output);
                    assert!(ended.output.contains("error[N0026]"), "{}", ended.output);
                }
            }
        }
    }
}
