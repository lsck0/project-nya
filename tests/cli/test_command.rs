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
        project.files_remove(&project.directory);
        project.main_write(source);
        project
    }

    /// Removes the files that an earlier run left below `directory`.
    fn files_remove(&self, directory: &Path) {
        for path in self.platform.files.read_dir(directory).unwrap_or_default() {
            match self.platform.files.read_dir(&path) {
                Ok(_) => self.files_remove(&path),
                Err(_) => self.platform.files.remove_file(&path).expect("what an earlier run left goes"),
            }
        }
    }

    pub fn main_write(&self, source: &str) {
        self.file_write("main.nl", &format!("scope main;\nconst main := fn() {{ }};\n{source}"));
    }

    pub fn file_write(&self, name: &str, text: &str) {
        self.platform.files.write(&self.directory.join(name), text.as_bytes()).expect("a file of the project writes");
    }

    pub fn path_of(&self, name: &str) -> String {
        self.directory.join(name).to_string_lossy().into_owned()
    }

    pub fn file_remove(&self, name: &str) {
        self.platform.files.remove_file(&self.directory.join(name)).expect("a file of the project goes");
    }

    pub fn bytes_of(&self, name: &str) -> Vec<u8> {
        self.platform.files.read(&self.directory.join(name)).expect("a file of the project reads")
    }

    /// The names of the files in one of the project's directories, none where it is not there.
    pub fn file_names(&self, directory: &str) -> Vec<String> {
        let paths = self.platform.files.read_dir(&self.directory.join(directory)).unwrap_or_default();
        paths.iter().filter_map(|path| Some(path.file_name()?.to_str()?.to_owned())).collect()
    }

    pub fn marks(&self) -> Option<String> {
        self.marks_in(MARKS_FILE)
    }

    pub fn marks_in(&self, file: &str) -> Option<String> {
        let marks = self.platform.files.read(&self.directory.join(file)).ok()?;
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
        self.command_run(["test", file], &[words, &["-format", format]].concat())
    }

    /// Runs one of `nya`'s commands on a file of the project, `words` behind it.
    pub fn command_run(&self, [command, file]: [&str; 2], words: &[&str]) -> TestRun {
        let nya = nya_path();
        let main = self.path_of(file);
        let line = [command, &main].into_iter().chain(words.iter().copied());
        self.program_run(&nya, line.map(str::to_owned).collect())
    }

    /// `nya test` of `main.nl` with `input` on its standard input.
    pub fn run_with_input(&self, input: &str) -> TestRun {
        let line = "printf %s \"$1\" | \"$2\" test \"$3\" -format json";
        let words = ["-c", line, "sh", input, &nya_path(), &self.path_of("main.nl")];
        self.program_run("sh", words.map(str::to_owned).to_vec())
    }

    fn program_run(&self, program: &str, arguments: Vec<String>) -> TestRun {
        let command = ProcessCommand { program: program.into(), arguments, directory: None, environment: Vec::new() };
        let ran = self.platform.processes.run(&crate::process::core_limited(&command)).expect("nya runs");
        let stdout = String::from_utf8(ran.stdout).expect("nya writes text");
        let events = stdout.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        TestRun { code: ran.code, events, stderr: String::from_utf8_lossy(&ran.stderr).into_owned() }
    }
}

/// The `nya` under test.
pub fn nya_path() -> String {
    Platform::real().environment.variable(NYA_VARIABLE).expect("NYA_BIN names the nya under test")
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

/// What the tests below take from C.
const PROCESS_FUNCTIONS: &str = "@c_import(.{ library = \"c\" })\nconst exit: fn(status: s32);\n\
                                 @c_import(.{ library = \"c\" })\nconst fork: fn() -> s32;\n\
                                 @c_import(.{ library = \"c\" })\nconst close: fn(descriptor: s32) -> s32;\n\
                                 @c_import(.{ library = \"c\" })\nconst sleep: fn(seconds: u32) -> u32;\n\
                                 @c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n";

#[test]
fn r009_a_test_that_did_not_return_in_its_own_process_has_not_passed() {
    let source = format!(
        "{PROCESS_FUNCTIONS}const LINE := \"nya test: returned\\n\";\n\
         #test\nconst pretends := fn() {{ write(2, LINE.start, LINE.count); exit(0); }};\n\
         #test\nconst sends_a_child := fn() {{ if fork() != 0 {{ sleep(1); exit(0); }} }};\n"
    );
    let project = Project::new("r009_pretended", &source);
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.pretends()=failed", "main.sends_a_child()=failed"]);
    assert_eq!(run.test("main.sends_a_child()")["finding"]["kind"], "exit");
    assert_eq!(project.marks(), None);
}

#[test]
fn r009_what_a_test_does_with_standard_error_and_its_children_fails_no_pass() {
    let source = format!(
        "{PROCESS_FUNCTIONS}const LINE := \"late\\n\";\n\
         #test\nconst closes := fn() {{ close(2); }};\n\
         #test\nconst leaves_a_child := fn() {{\n    if fork() == 0 {{\n        for i in 0..200000 {{\n            \
         write(2, LINE.start, LINE.count);\n        }}\n        exit(0);\n    }}\n}};\n"
    );
    let project = Project::new("r009_outlived", &source);
    for _ in 0..4 {
        let run = project.run(&[]);
        assert_code(&run, 0);
        assert_eq!(run.outcomes(), ["main.closes()=passed", "main.leaves_a_child()=passed"]);
        assert!(!run.events.iter().any(|event| event["text"].as_str().is_some_and(|text| text.contains("returned"))));
    }
}

#[test]
fn r009_a_test_reads_nothing_of_what_its_run_is_given() {
    let source = format!(
        "{PROCESS_FUNCTIONS}@c_import(.{{ library = \"c\" }})\nconst getchar: fn() -> s32;\n\
         #test\nconst reads := fn() {{ if getchar() != -1 {{ exit(3); }} }};\n"
    );
    let project = Project::new("r009_input", &source);
    let run = project.run_with_input("some input");
    assert_code(&run, 0);
    assert_eq!(run.outcomes(), ["main.reads()=passed"]);
}

#[test]
fn a_test_begins_with_the_context_as_the_program_starts_it() {
    let source = "#context.State\nconst Game := struct { level: u32 = 7; };\n\
                  const level_raise := fn() -> u32 { context.state.level += 1; return 64 / (9 - context.state.level); };\n\
                  #test\nconst first := fn() { let raised := level_raise(); };\n\
                  #test\nconst second := fn() { let raised := level_raise(); };\n\
                  #test\nconst twice := fn() { let raised := level_raise() + level_raise(); };\n";
    let run = Project::new("context_of_a_test", source).run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.first()=passed", "main.second()=passed", "main.twice()=failed"]);
}

#[test]
fn a_with_in_a_test_ends_with_it() {
    let source = "#context.State\nconst Game := struct { level: u32 = 7; };\n\
                  const left := fn() -> u32 { return 64 / (9 - context.state.level); };\n\
                  #test\nconst inside := fn() { with context.state.level = 8 { let value := left(); } };\n\
                  #test\nconst trapped := fn() { with context.state.level = 9 { let value := left(); } };\n\
                  #test\nconst after := fn() { with context.state.level = 9 { } let value := left(); };\n";
    let run = Project::new("with_of_a_test", source).run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.after()=passed", "main.inside()=passed", "main.trapped()=failed"]);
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
