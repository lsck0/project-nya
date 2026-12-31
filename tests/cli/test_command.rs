//! `nya test` through `$NYA_BIN`: which tests of a program run and what became of each, R-009.

use std::path::{Path, PathBuf};

use harness::sim::{Platform, ProcessCommand};
use serde_json::Value;

const NYA_VARIABLE: &str = "NYA_BIN";
const PROGRAM_DIRECTORY: &str = "target/cli/tests";
pub const MARKS_FILE: &str = "passed_tests.txt";

/// A program in a project of its own, without a mark.
pub struct Project {
    platform: Platform,
    directory: PathBuf,
}

/// What a run said: its events under `json` and its standard error.
pub struct TestRun {
    pub code: Option<i32>,
    pub events: Vec<Value>,
    pub stderr: String,
}

impl Project {
    /// The project of the test `name`, its `main.nl` holding `source` and an empty `main`.
    pub fn new(name: &str, source: &str) -> Self {
        let platform = Platform::real();
        let project = Self { platform, directory: Path::new(PROGRAM_DIRECTORY).join(name) };
        let left = project.platform.files.read_dir(&project.directory).unwrap_or_default();
        for path in left.iter().filter(|path| project.platform.files.read_dir(path).is_err()) {
            project.platform.files.remove_file(path).expect("what an earlier run left goes");
        }
        project.main_write(source);
        project
    }

    pub fn main_write(&self, source: &str) {
        self.file_write("main.nl", &format!("scope main;\nconst main := fn() {{ }};\n{source}"));
    }

    pub fn file_write(&self, name: &str, text: &str) {
        self.platform.files.write(&self.directory.join(name), text.as_bytes()).expect("a file of the project writes");
    }

    pub fn file_remove(&self, name: &str) {
        self.platform.files.remove_file(&self.directory.join(name)).expect("a file of the project goes");
    }

    pub fn marks(&self) -> Option<String> {
        let marks = self.platform.files.read(&self.directory.join(MARKS_FILE)).ok()?;
        Some(String::from_utf8(marks).expect("the marks are text"))
    }

    /// The names of the marks, in the order of their lines.
    pub fn marked(&self) -> Vec<String> {
        let marks = self.marks().unwrap_or_default();
        marks.lines().map(|line| line.splitn(3, ' ').nth(2).expect("a hash, a root and a name").to_owned()).collect()
    }

    pub fn run(&self, words: &[&str]) -> TestRun {
        self.run_in("json", words)
    }

    pub fn run_in(&self, format: &str, words: &[&str]) -> TestRun {
        self.run_file("main.nl", format, words)
    }

    pub fn run_file(&self, file: &str, format: &str, words: &[&str]) -> TestRun {
        let nya = self.platform.environment.variable(NYA_VARIABLE).expect("NYA_BIN names the nya under test");
        let main = self.directory.join(file).to_string_lossy().into_owned();
        let line = ["test", &main].into_iter().chain(words.iter().copied()).chain(["-format", format]);
        let command = ProcessCommand {
            program: nya.into(),
            arguments: line.map(str::to_owned).collect(),
            directory: None,
            environment: Vec::new(),
        };
        let ran = self.platform.processes.run(&crate::process::core_limited(&command)).expect("nya runs");
        let stdout = String::from_utf8(ran.stdout).expect("nya writes text");
        let events = stdout.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        TestRun { code: ran.code, events, stderr: String::from_utf8_lossy(&ran.stderr).into_owned() }
    }
}

impl TestRun {
    pub fn tests(&self) -> impl Iterator<Item = &Value> {
        self.events.iter().filter(|event| event["event"] == "test")
    }

    pub fn test(&self, name: &str) -> &Value {
        let found = self.tests().find(|event| event["symbol"] == name);
        found.unwrap_or_else(|| panic!("no event of `{name}`: {:?} {}", self.events, self.stderr))
    }

    /// `<name>=<outcome>` of every test event, in their order.
    pub fn outcomes(&self) -> Vec<String> {
        let text = |event: &Value, field: &str| event[field].as_str().unwrap_or_default().to_owned();
        self.tests().map(|event| format!("{}={}", text(event, "symbol"), text(event, "outcome"))).collect()
    }

    pub fn count(&self, name: &str) -> u64 {
        let summary = self.events.last().expect("a run ends with its summary");
        summary["counts"][name].as_u64().unwrap_or_else(|| panic!("the summary counts `{name}`: {summary}"))
    }
}

pub const ADDS: &str = "#test\nconst adds := fn() { let sum := 1 + 1; };\n";
/// `adds` with a body that traps.
pub const ADDS_BROKEN: &str = "#test\nconst adds := fn() { let none: u32 = 0; let divided := 6 / none; };\n";
pub const KEEPS: &str = "#test\nconst keeps := fn() { let kept := 7; };\n";

pub fn assert_code(run: &TestRun, code: i32) {
    assert_eq!(run.code, Some(code), "{:?} {}", run.events, run.stderr);
}

#[test]
fn r009_each_test_runs_alone_and_a_trap_ends_no_other() {
    let source = format!("{}{ADDS_BROKEN}{KEEPS}", ADDS.replace("adds", "sums"));
    let project = Project::new("r009_alone", &source);
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.adds()=failed", "main.keeps()=passed", "main.sums()=passed"]);
    let finding = &run.test("main.adds()")["finding"];
    assert_eq!(finding["kind"], "trap");
    let message = finding["message"].as_str().expect("a trap says where it stands");
    assert!(message.starts_with("division at "), "{message}");
    assert!(message.contains("main.nl:6:"), "{message}");
    assert_eq!((run.count("passed"), run.count("failed")), (2, 1));
}

#[test]
fn r009_a_test_that_returns_a_failure_fails_and_one_that_returns_none_passes() {
    let source = "const Wrong := struct { why: u32; };\n\
                  #test\nconst fails := fn() -> Result(void, Wrong) { return .error(.{ why = 3 }); };\n\
                  #test\nconst succeeds := fn() -> Result(void, Wrong) { return .value({}); };\n";
    let project = Project::new("r009_failure", source);
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.fails()=failed", "main.succeeds()=passed"]);
    assert_eq!(run.test("main.fails()")["finding"]["kind"], "failure");
}

#[test]
fn r009_a_test_that_ends_its_process_has_not_passed_whatever_the_status() {
    let source = "@c_import(.{ library = \"c\" })\nconst exit: fn(status: s32);\n\
                  #test\nconst leaves := fn() { exit(0); };\n";
    let project = Project::new("r009_exit", source);
    let run = project.run(&[]);
    assert_code(&run, 1);
    let finding = &run.test("main.leaves()")["finding"];
    assert_eq!(finding["kind"], "exit");
    assert_eq!(finding["message"], "it ended its process with exit code 0 and did not return");
}

#[test]
fn r009_a_test_that_returns_another_type_is_an_error_at_its_tag() {
    let project = Project::new("r009_wrong", "#test\nconst counts := fn() -> u32 { return 3; };\n");
    let run = project.run(&[]);
    assert_code(&run, 1);
    let diagnostic = run.events.iter().find(|event| event["event"] == "diagnostic").expect("an error is told");
    let message = diagnostic["message"].as_str().unwrap_or_default();
    assert!(message.contains("`#test` returns nothing or `Result(void, E)`"), "{message}");
    assert!(message.contains("`u32`"), "{message}");
    assert_eq!(diagnostic["spans"][0]["line"], 3);
    let project = Project::new("r009_no_function", "#test\nconst COUNT: u32 = 3;\n");
    assert_code(&project.run(&[]), 1);
}

#[test]
fn r009_a_test_with_parameters_waits_for_its_phase() {
    let project = Project::new("r009_property", "#test\nconst holds := fn(value: u32) { };\n");
    let run = project.run(&[]);
    assert_code(&run, 2);
    assert!(run.stderr.contains("not supported yet: P7"), "{}", run.stderr);
    assert!(run.stderr.contains("main.holds("), "{}", run.stderr);
}

#[test]
fn r009_only_and_match_run_what_they_name_and_nothing_else() {
    let project = Project::new("r009_selection", &format!("{ADDS}{KEEPS}"));
    assert_eq!(project.run(&["-only", "main.adds()"]).outcomes(), ["main.adds()=passed"]);
    assert_eq!(project.run(&["-only", "main.adds() -> void"]).outcomes(), ["main.adds()=passed"]);
    assert_eq!(project.run(&["-match", "keep"]).outcomes(), ["main.keeps()=passed"]);
    let stale = project.run(&["-only", "main.add()"]);
    assert_code(&stale, 2);
    assert!(stale.stderr.contains("did you mean `main.adds()`"), "{}", stale.stderr);
    assert_code(&project.run(&["-match", "nothing"]), 2);
}

#[test]
fn r009_what_a_later_phase_brings_is_refused() {
    let project = Project::new("r009_later", ADDS);
    assert_code(&project.run(&[]), 0);
    for words in [&["affected"][..], &["coverage"], &["reference"], &["mutants"], &["-seed", "3"]] {
        let run = project.run(words);
        assert_code(&run, 2);
        assert!(run.stderr.contains("not supported yet: P7"), "{words:?}: {}", run.stderr);
    }
}

#[test]
fn r009_a_build_holds_no_test() {
    let project = Project::new("r009_dropped", ADDS_BROKEN);
    let nya = project.platform.environment.variable(NYA_VARIABLE).expect("NYA_BIN names the nya under test");
    let main = project.directory.join("main.nl").to_string_lossy().into_owned();
    let line = ["build", &main, "-compiler_dump", "codegen", "-format", "short"].map(str::to_owned).to_vec();
    let command = ProcessCommand { program: nya.into(), arguments: line, directory: None, environment: Vec::new() };
    let built = project.platform.processes.run(&command).expect("nya runs");
    let dumped = String::from_utf8_lossy(&built.stdout);
    assert_eq!(built.code, Some(0), "{dumped}");
    assert!(dumped.contains("main.main()"), "{dumped}");
    assert!(!dumped.contains("main.adds()"), "{dumped}");
}
