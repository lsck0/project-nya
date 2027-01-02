//! `nya test <file>`, R-009, and what it says of a test that passed once, R-443.
//!
//! 1. `check` checks the program as every command does, `marks_place` finds its marks and `marks_read` reads which
//!    tests have passed.
//! 2. `tests_select` takes the tests that `-only` or `-match` names, all without either.
//! 3. `tests_refuse` ends the run at a selected test that this compiler cannot run.
//! 4. `tests_build` gives one executable of this run alone, which runs the test whose number it is given.
//! 5. `tests_run` starts it once for each test, on all threads, and `process_judge` says how each ended.
//! 6. `outcomes_report` writes what became of each test in the order of their names, a failure of a marked one as a
//!    regression.
//! 7. `lost_report` writes the marks whose tests are gone and `elsewhere_report` counts those of other programs, in a
//!    run of every test.
//! 8. `marks_write` marks the tests that passed, but under `+check`.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{self, CodegenOptions, modules_generate};
use backend::link::{ExecutableOwn, libraries_read};
use backend::lower;
use frontend::check::{TestFunction, TestResult};
use frontend::diagnostic::{Event, Format, Position};
use frontend::loader::Loaded;
use harness::jobs::{self, Executor};
use harness::sim::{Platform, ProcessCommand, ProcessOutput, ProcessStream, Processes, StreamedRun};
use serde_json::{Map, Value, json};

use crate::commands::{Invocation, suggestion};
use crate::passed_tests::{
    JudgedProgram, MarkChange, MarkKey, Marks, MarksError, MarksPlace, marks_judge, marks_place, marks_read,
    marks_write,
};
use crate::{
    EXIT_ENVIRONMENT, EXIT_PROGRAM, EXIT_SUCCESS, EXIT_USAGE, OBJECT_DIRECTORY, Output, Target, archives_directory,
    check, link_report, objects_or_crash, output_event, shell_quote,
};

/// The status of a program that a trap ended, R-121, and how the line it writes then starts.
const TRAP_STATUS: i32 = 101;
const TRAP_LINE_START: &str = "trap: ";
/// The directory of the tests' objects and executables below that of every build's objects.
const TEST_OBJECT_DIRECTORY: &str = "tests";

/// The line that asks for the tests and what it runs on.
#[derive(Clone, Copy)]
pub(crate) struct TestLine<'run> {
    pub invocation: &'run Invocation,
    pub target: &'run Target,
    pub platform: &'run Platform,
    pub executor: &'run dyn Executor,
    pub output: &'run Output<'run>,
}

/// A checked program, the line that runs its tests and where its marks stand.
struct TestRun<'run> {
    line: TestLine<'run>,
    loaded: Loaded,
    root: PathBuf,
    marks: MarksPlace,
}

pub(crate) fn test(line: TestLine<'_>) -> u8 {
    let TestLine { invocation, target, platform, executor, output } = line;
    let _span = harness::probe!("test");
    let row = invocation.text("target").map_or(codegen_llvm::Target::host(), codegen_llvm::Target::find);
    let Some(row) = row else {
        output.error("nya test: nya has no target for this host, and runs tests on no other");
        return EXIT_USAGE;
    };
    if codegen_llvm::Target::host() != Some(row) {
        harness::not_supported("P8");
    }
    let (exit_code, loaded) = check(invocation, target, platform, executor, output);
    let Some((loaded, root)) = loaded.filter(|_| exit_code == EXIT_SUCCESS) else { return exit_code };
    output.counts.name(&["passed", "failed", "regressions", "missing", "elsewhere", "unmarked"]);
    let place = match marks_place(&*platform.files, &loaded.database.layout().project, &root) {
        Ok(place) => place,
        Err(error) => {
            output.error(&format!("nya test: the directory of `{}` cannot be read: {error}", target.path_shown(&root)));
            return EXIT_ENVIRONMENT;
        }
    };
    let run = TestRun { line, loaded, root, marks: place };
    let marks = match marks_read(&*platform.files, &run.marks) {
        Ok(marks) => marks,
        Err(error) => return run.marks_error_report(&error),
    };
    let tests = run.loaded.database.test_functions();
    let root_exists = |root: &Path| platform.files.exists(&run.marks.directory.join(root));
    let judged = marks_judge(marks, &JudgedProgram { root: &run.marks.root, tests: &tests, root_exists: &root_exists });
    let is_selection = invocation.text("only").or(invocation.text("match")).is_some();
    let (selected, marked_as) = run.tests_select(&tests, judged.marked_as);
    if selected.is_empty() && is_selection {
        return run.selection_empty_report(&tests, &judged.lost);
    }
    if let Some(exit_code) = run.tests_refuse(&selected) {
        return exit_code;
    }
    if tests.is_empty() {
        run.notice_write(&format!("`{}` tags no function `#test`", target.path_shown(&run.root)));
    }
    let mut changes = Vec::new();
    if !selected.is_empty() {
        let executable = match run.tests_build(row, &selected) {
            Ok(executable) => executable,
            Err(exit_code) => return exit_code,
        };
        let ended = match run.tests_run(executable.path(), selected.len()) {
            Ok(ended) => ended,
            Err(exit_code) => return exit_code,
        };
        changes = run.outcomes_report(&selected, marked_as, ended);
    }
    if !is_selection {
        run.lost_report(&judged.lost);
        run.elsewhere_report(&judged.elsewhere);
    }
    if !invocation.boolean("check")
        && let Err(error) = marks_write(platform, &run.marks, &changes)
    {
        return run.marks_error_report(&error);
    }
    let failures = ["failed", "missing", "unmarked"].iter().map(|name| output.counts.of(name)).sum::<u64>();
    if failures > 0 { EXIT_PROGRAM } else { EXIT_SUCCESS }
}

/// What a test's process is told: the number of its test, and the line that says it returned.
struct TestProcess {
    number: usize,
    returned_line: String,
}

/// A test's process that ended. `has_returned` says that the test did, in that process.
struct TestEnded {
    output: ProcessOutput,
    has_returned: bool,
}

/// How a test ended.
enum TestEnd {
    Passed,
    Failed(Finding),
}

/// What is wrong with a test, the `finding` of its event, R-336.
struct Finding {
    kind: &'static str,
    message: String,
}

impl TestRun<'_> {
    /// The selected tests, and for each the name its mark stands under.
    fn tests_select(
        &self,
        tests: &[TestFunction],
        marked_as: Vec<Option<MarkKey>>,
    ) -> (Vec<TestFunction>, Vec<Option<MarkKey>>) {
        let database = &self.loaded.database;
        let is_selected = |test: &TestFunction| {
            if let Some(symbol) = self.line.invocation.text("only") {
                return test.name == symbol || database.function_symbol(test.declaration) == symbol;
            }
            let text = self.line.invocation.text("match");
            text.is_none_or(|text| database.function_symbol(test.declaration).contains(text))
        };
        tests
            .iter()
            .zip(marked_as)
            .filter(|(test, _)| is_selected(test))
            .map(|(test, mark)| (test.clone(), mark))
            .unzip()
    }

    /// The usage error of a `-only` or `-match` that names no test.
    fn selection_empty_report(&self, tests: &[TestFunction], marks: &Marks) -> u8 {
        let Some(symbol) = self.line.invocation.text("only") else {
            let text = self.line.invocation.text("match").unwrap_or_default();
            self.line.output.error(&format!("nya test: no test's symbol contains `{text}`"));
            return EXIT_USAGE;
        };
        let name = symbol.split_once(" -> ").map_or(symbol, |(name, _)| name);
        let closest = suggestion(name, tests.iter().map(|test| test.name.as_str()));
        let mark = marks.iter().find(|(key, _)| key.name == name);
        let marked = mark.map_or_else(String::new, |(_, mark)| {
            format!(", and it passed once, {}:{}", self.marks_path_shown(), mark.line)
        });
        self.line.output.error(&format!("nya test: `{symbol}` is no test{marked}{closest}"));
        EXIT_USAGE
    }

    /// The exit code of a run with a selected test that waits for a later phase.
    fn tests_refuse(&self, tests: &[TestFunction]) -> Option<u8> {
        let mut exit_code = None;
        for test in tests.iter().filter(|test| test.result == TestResult::TakesArguments) {
            let place = self.place_of(test);
            let name = &test.name;
            self.line.output.error(&format!(
                "nya test: not supported yet: P7, the test `{name}` with parameters at {}:{}:{}",
                place.file, place.position.line, place.position.column
            ));
            exit_code = Some(EXIT_USAGE);
        }
        exit_code
    }

    /// Builds the executable of the selected tests, or gives the exit code of a failed link.
    fn tests_build(&self, row: &'static codegen_llvm::Target, tests: &[TestFunction]) -> Result<ExecutableOwn<'_>, u8> {
        let _span = harness::probe!("test.build", tests.len() as u64);
        let loaded = &self.loaded;
        let reached = lower::tests_reach(loaded, tests);
        let mut modules = lower::modules_lower(loaded, &reached, |path| self.line.target.path_shown(path));
        modules.push(lower::test_root_lower(&loaded.database, tests, &reached));
        // The kind `test` has the level of `dev`, R-134.
        let mode = match self.line.invocation.kind_named() {
            Some("debug") => CodegenOptions::host(),
            Some("release") => CodegenOptions::release(),
            _ => CodegenOptions::dev(),
        };
        let options = CodegenOptions { target: row.options(), ..mode };
        let objects = objects_or_crash(modules_generate(self.line.executor, modules, &options));
        let names = lower::program_libraries(loaded, &reached);
        // No build writes there.
        let object_directory = loaded.database.layout().project.join(OBJECT_DIRECTORY).join(TEST_OBJECT_DIRECTORY);
        let executable = ExecutableOwn::draw(self.line.platform, &object_directory);
        libraries_read(self.line.platform, row, &archives_directory(self.line.platform), &names)
            .and_then(|libraries| executable.link(&objects, &libraries))
            .map_err(|error| link_report(loaded, &self.root, &error, self.line.output))?;
        Ok(executable)
    }

    /// Runs each test in a process of its own and gives what each wrote and its status, in the order of their numbers.
    fn tests_run(&self, executable: &Path, test_count: usize) -> Result<Vec<TestEnded>, u8> {
        let _span = harness::probe!("test.run", test_count as u64);
        let processes = Arc::clone(&self.line.platform.processes);
        let program = executable.to_path_buf();
        let run_one = move |process: TestProcess| process_run(&*processes, &program, process);
        let mut ended = Vec::with_capacity(test_count);
        for ran in jobs::map(self.line.executor, self.processes_draw(test_count), Arc::new(run_one)) {
            match ran {
                Ok(Ok(test)) => ended.push(test),
                Ok(Err(error)) => {
                    self.line.output.error(&format!("nya test: `{}` did not start: {error}", executable.display()));
                    return Err(EXIT_ENVIRONMENT);
                }
                Err(record) => harness::crash::panic_resume(record),
            }
        }
        Ok(ended)
    }

    /// The processes of the tests, each with a line that holds a value drawn for it.
    fn processes_draw(&self, test_count: usize) -> Vec<TestProcess> {
        let mut drawn = vec![0; test_count * size_of::<u64>()];
        self.line.platform.entropy.fill(&mut drawn);
        let (values, _) = drawn.as_chunks();
        let lines = values.iter().map(|value| format!("nya test: returned {:016x}\n", u64::from_le_bytes(*value)));
        lines.enumerate().map(|(number, returned_line)| TestProcess { number, returned_line }).collect()
    }

    /// Writes what each test wrote and what became of it, and gives the marks of those that passed or have a new name.
    fn outcomes_report(
        &self,
        tests: &[TestFunction],
        marked_as: Vec<Option<MarkKey>>,
        ended: Vec<TestEnded>,
    ) -> Vec<MarkChange> {
        let mut changes = Vec::with_capacity(tests.len());
        for ((test, marked_as), mut ended) in tests.iter().zip(marked_as).zip(ended) {
            let end = process_judge(&mut ended);
            self.program_output_write(&test.name, ProcessStream::Output, &ended.output.stdout);
            self.program_output_write(&test.name, ProcessStream::Error, &ended.output.stderr);
            let key = MarkKey { name: test.name.clone(), root: self.marks.root.clone() };
            let has_passed = matches!(end, TestEnd::Passed);
            match end {
                TestEnd::Passed => self.passed_report(test, marked_as.as_ref() == Some(&key)),
                TestEnd::Failed(finding) => self.failed_report(test, marked_as.is_some(), &finding),
            }
            let former = marked_as.filter(|marked_as| *marked_as != key);
            if has_passed || former.is_some() {
                changes.push(MarkChange { key, hash: test.hash, former });
            }
        }
        changes
    }

    /// A test's own output: an `output` event that names the test under `json`, else its bytes on the stream it chose.
    fn program_output_write(&self, name: &str, stream: ProcessStream, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.line.output.format != Format::Json {
            self.line.output.program(stream, bytes);
            return;
        }
        let stream_name = if stream == ProcessStream::Output { "stdout" } else { "stderr" };
        let mut event = output_event(stream_name, bytes);
        event.fields.insert("test".to_owned(), name.into());
        self.line.output.event(&event);
    }

    fn passed_report(&self, test: &TestFunction, is_marked: bool) {
        self.line.output.counts.add("passed", 1);
        let event = TestEvent { name: &test.name, place: self.place_of(test), outcome: "passed", is_regression: false };
        if is_marked || !self.line.invocation.boolean("check") {
            let short = format!("{}: passed: {}", event.place, test.name);
            self.event_write(event.fields(), &short, &format!("{}: passed", test.name));
            return;
        }
        self.line.output.counts.add("unmarked", 1);
        let file = self.marks_path_shown();
        let message = format!("it passes and `{file}` has no line of it: run `nya test` and commit that file");
        let finding = Finding { kind: "unmarked", message };
        self.failure_write(&event, &finding, &format!("{} is unmarked", test.name));
    }

    fn failed_report(&self, test: &TestFunction, is_regression: bool, finding: &Finding) {
        self.line.output.counts.add("failed", 1);
        let event = TestEvent { name: &test.name, place: self.place_of(test), outcome: "failed", is_regression };
        let mut said = format!("{} fails", test.name);
        if is_regression {
            self.line.output.counts.add("regressions", 1);
            said.push_str(", and it passed once");
        }
        self.failure_write(&event, finding, &said);
    }

    /// Writes the marks of this program whose tests are gone, and those of a program that is.
    fn lost_report(&self, lost: &Marks) {
        for (MarkKey { name, root }, mark) in lost {
            self.line.output.counts.add("missing", 1);
            let place = Place { file: self.marks_path_shown(), position: Position { line: mark.line, column: 1 } };
            let message = "restore it, or give it up by removing this line".to_owned();
            let finding = Finding { kind: "missing", message };
            let event = TestEvent { name, place, outcome: "missing", is_regression: false };
            let said = format!("{name} passed once and is no test of `{}` any more", root.display());
            self.failure_write(&event, &finding, &said);
        }
    }

    /// Counts the marks of the project's other programs, whose own runs judge them, and names those.
    fn elsewhere_report(&self, elsewhere: &Marks) {
        self.line.output.counts.add("elsewhere", elsewhere.len() as u64);
        let roots: BTreeSet<&Path> = elsewhere.keys().map(|key| key.root.as_path()).collect();
        if !roots.is_empty() {
            let roots: Vec<String> = roots.iter().map(|root| format!("`{}`", root.display())).collect();
            self.notice_write(&format!("the marks of {} are judged by their own runs", roots.join(", ")));
        }
    }

    /// Writes what a run that succeeds has to say beside its tests, on standard error. `json` has it in the counts.
    fn notice_write(&self, said: &str) {
        if self.line.output.format != Format::Json {
            self.line.output.error(&format!("nya test: {said}"));
        }
    }

    /// Writes a test's event: its object under `json`, else its line or its longer form.
    fn event_write(&self, fields: Map<String, Value>, short: &str, human: &str) {
        let [short, human] = [short, human].map(|text| format!("{text}\n"));
        self.line.output.event(&Event { kind: "test", fields, short, human });
    }

    /// Writes the event of a test that is not as it should be, `short`'s line on standard error, R-336.
    fn failure_write(&self, event: &TestEvent<'_>, finding: &Finding, said: &str) {
        let Finding { kind, message } = finding;
        let TestEvent { name, place, outcome, .. } = event;
        if self.line.output.format == Format::Short {
            self.line.output.error(&format!("{place}: error[{kind}]: {said}: {message}"));
            return;
        }
        let mut fields = event.fields();
        fields.insert("finding".to_owned(), json!({ "kind": kind, "message": message, "stacks": [], "seed": null }));
        if *outcome == "failed" {
            fields.insert("repro".to_owned(), self.repro(name).into());
        }
        self.event_write(fields, "", &format!("{name}: {kind}\n  {said}: {message}\n  {place}"));
    }

    /// The line that runs the one test again as this run did, R-338.
    fn repro(&self, name: &str) -> String {
        let mut words = vec!["nya".to_owned(), "test".to_owned()];
        words.extend(self.line.invocation.positionals.iter().map(|path| shell_quote(path)));
        words.extend(self.line.invocation.build_arguments.iter().map(|word| shell_quote(word)));
        if let Some(target) = self.line.invocation.text("target") {
            words.extend(["-target".to_owned(), shell_quote(target)]);
        }
        words.extend(["-only".to_owned(), shell_quote(name)]);
        words.join(" ")
    }

    fn place_of(&self, test: &TestFunction) -> Place {
        let database = &self.loaded.database;
        let position = database.declaration_name_place(test.declaration).unwrap_or(Position { line: 1, column: 1 });
        Place { file: self.line.target.path_shown(database.path(test.declaration.file(database))), position }
    }

    fn marks_path_shown(&self) -> String {
        self.line.target.path_shown(&self.marks.path)
    }

    /// Reports marks that cannot be used, so that no test runs whose mark would be lost.
    fn marks_error_report(&self, error: &MarksError) -> u8 {
        let shown = |file: &Path| self.line.target.path_shown(file);
        let (said, exit_code) = match error {
            MarksError::Malformed { file, line } => (
                format!(
                    "{}:{line}:1: error[marks]: a line is 16 hexadecimal digits, a program's root file and a test's name",
                    shown(file)
                ),
                EXIT_PROGRAM,
            ),
            MarksError::Elsewhere { file, line, moved } => (
                format!(
                    "{}:{line}:1: error[marks]: the marks of this program belong in `{}`: move the line there as \
                     `{moved}`, or remove it",
                    shown(file),
                    self.marks_path_shown()
                ),
                EXIT_PROGRAM,
            ),
            MarksError::Unread { file, error } => {
                (format!("nya test: `{}` cannot be read and written: {error}", shown(file)), EXIT_ENVIRONMENT)
            }
        };
        self.line.output.error(&said);
        exit_code
    }
}

/// Where a test or its mark stands, as the command line writes the way there.
struct Place {
    file: String,
    position: Position,
}

impl std::fmt::Display for Place {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}:{}", self.file, self.position.line, self.position.column)
    }
}

/// What a run says of one test, R-336.
struct TestEvent<'run> {
    name: &'run str,
    place: Place,
    outcome: &'static str,
    is_regression: bool,
}

impl TestEvent<'_> {
    /// The fields of the event without a finding.
    fn fields(&self) -> Map<String, Value> {
        let mut fields = Map::new();
        fields.insert("symbol".to_owned(), self.name.into());
        fields.insert("file".to_owned(), self.place.file.as_str().into());
        fields.insert("line".to_owned(), self.place.position.line.into());
        fields.insert("column".to_owned(), self.place.position.column.into());
        fields.insert("outcome".to_owned(), self.outcome.into());
        fields.insert("regression".to_owned(), self.is_regression.into());
        fields.insert("finding".to_owned(), Value::Null);
        fields.insert("repro".to_owned(), Value::Null);
        fields
    }
}

/// Runs the process of one test to its end and takes out of what it wrote the line that says the test returned. A child
/// that the test left running is not waited for.
fn process_run(processes: &dyn Processes, program: &Path, process: TestProcess) -> io::Result<TestEnded> {
    let TestProcess { number, returned_line } = process;
    let command = ProcessCommand {
        program: program.to_path_buf(),
        arguments: vec![number.to_string(), returned_line.clone()],
        directory: None,
        environment: Vec::new(),
    };
    let mut output = ProcessOutput { code: None, stdout: Vec::new(), stderr: Vec::new() };
    let mut receive = |stream: ProcessStream, bytes: &[u8]| {
        match stream {
            ProcessStream::Output => output.stdout.extend_from_slice(bytes),
            ProcessStream::Error => output.stderr.extend_from_slice(bytes),
        }
        true
    };
    // What the caller gives `nya test` to read decides no test.
    let run = StreamedRun { are_own: [false; 2], has_input: false, started: &mut || {}, receive: &mut receive };
    output.code = processes.run_streamed(&command, run)?;
    let returned_at = output.stderr.windows(returned_line.len()).position(|bytes| bytes == returned_line.as_bytes());
    if let Some(start) = returned_at {
        output.stderr.drain(start..start + returned_line.len());
    }
    Ok(TestEnded { output, has_returned: returned_at.is_some() })
}

/// How a test ended, by what its process says and never by the status alone, which a test that ends its process by
/// itself chooses. The line of a trap is taken out of what the test wrote.
fn process_judge(ended: &mut TestEnded) -> TestEnd {
    let Some(status) = ended.output.code else {
        return TestEnd::Failed(Finding { kind: "signal", message: "a signal ended its process".to_owned() });
    };
    if ended.has_returned && status == i32::from(lower::TEST_PASSED) {
        return TestEnd::Passed;
    }
    if ended.has_returned && status == i32::from(lower::TEST_FAILED) {
        return TestEnd::Failed(Finding { kind: "failure", message: "it returned a failure".to_owned() });
    }
    if status == TRAP_STATUS
        && let Some(message) = trap_line_take(&mut ended.output.stderr)
    {
        return TestEnd::Failed(Finding { kind: "trap", message });
    }
    let how = if ended.has_returned { "after it returned" } else { "and did not return" };
    let message = format!("it ended its process with exit code {status} {how}");
    TestEnd::Failed(Finding { kind: "exit", message })
}

/// Takes the last line of `written` out when a trap wrote it, and gives what it says.
fn trap_line_take(written: &mut Vec<u8>) -> Option<String> {
    let text = written.strip_suffix(b"\n").unwrap_or(written);
    let start = text.iter().rposition(|&byte| byte == b'\n').map_or(0, |newline| newline + 1);
    let line = String::from_utf8_lossy(&text[start..]);
    let said = line.strip_prefix(TRAP_LINE_START)?.to_owned();
    written.truncate(start);
    Some(said)
}
