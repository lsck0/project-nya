//! The marks of the tests that passed once, R-443: `passed_tests.txt` as `nya test` reads, judges and writes it.

use serde_json::Value;

use crate::test_command::{ADDS, ADDS_BROKEN, KEEPS, MARKS_FILE, Project, assert_code};

#[test]
fn r443_a_test_that_passed_once_and_fails_is_a_regression_and_another_is_none() {
    let project = Project::new("r443_regression", ADDS);
    assert_code(&project.run(&[]), 0);
    assert_eq!(project.marked(), ["main.adds()"]);
    let marks = project.marks();
    let never = ADDS_BROKEN.replace("adds", "never");
    project.main_write(&format!("{ADDS_BROKEN}{never}"));
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.test("main.adds()")["regression"], true);
    assert_eq!(run.test("main.never()")["regression"], false);
    assert_eq!((run.count("failed"), run.count("regressions")), (2, 1));
    assert_eq!(project.marks(), marks, "a failure changes no mark");
    let said = project.run_in("short", &[]).stderr;
    assert!(said.contains("main.adds() fails, and it passed once: division at "), "{said}");
    assert!(said.contains("main.never() fails: division at "), "{said}");
}

#[test]
fn r443_a_marked_test_that_is_gone_is_missing_until_its_line_is_removed() {
    let project = Project::new("r443_missing", &format!("{ADDS}{KEEPS}"));
    assert_code(&project.run(&[]), 0);
    project.main_write(ADDS);
    let run = project.run(&[]);
    assert_code(&run, 1);
    let missing = run.test("main.keeps()");
    assert_eq!((&missing["outcome"], &missing["line"]), (&Value::from("missing"), &Value::from(2)));
    assert!(missing["file"].as_str().is_some_and(|file| file.ends_with(MARKS_FILE)), "{missing}");
    assert_eq!(project.marked(), ["main.adds()", "main.keeps()"], "no run gives a test up");
    assert_code(&project.run(&["-only", "main.adds()"]), 0);
    let only = project.run(&["-only", "main.keeps()"]);
    assert_code(&only, 2);
    assert!(only.stderr.contains("it passed once"), "{}", only.stderr);
    let marks = project.marks().expect("there are marks");
    let kept: String = marks.lines().filter(|line| !line.contains("keeps")).map(|line| format!("{line}\n")).collect();
    project.file_write(MARKS_FILE, &kept);
    assert_code(&project.run(&[]), 0);
}

#[test]
fn r443_a_test_without_its_tag_is_missing() {
    let project = Project::new("r443_untagged", ADDS);
    assert_code(&project.run(&[]), 0);
    project.main_write(&ADDS.replace("#test\n", ""));
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.adds()=missing"]);
}

#[test]
fn r443_a_renamed_test_takes_its_mark_along_and_can_regress() {
    let project = Project::new("r443_renamed", ADDS);
    assert_code(&project.run(&[]), 0);
    project.main_write(&format!("// Moved.\n\n{}", ADDS.replace("adds", "sums")));
    let checked = project.run(&["+check"]);
    assert_code(&checked, 1);
    assert_eq!((checked.count("unmarked"), checked.count("missing")), (1, 0));
    assert_eq!(project.marked(), ["main.adds()"], "`+check` writes nothing");
    assert_code(&project.run(&[]), 0);
    assert_eq!(project.marked(), ["main.sums()"]);
    // The test under a new name fails through what it calls.
    let through =
        "const divided := fn() -> u32 { return 6 / 3; };\n#test\nconst uses := fn() { let answer := divided(); };\n";
    let project = Project::new("r443_renamed_broken", through);
    assert_code(&project.run(&[]), 0);
    let broken = "const divided := fn() -> u32 { let none: u32 = 0; return 6 / none; };\n";
    project.main_write(&format!("{broken}#test\nconst calls := fn() {{ let answer := divided(); }};\n"));
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.test("main.calls()")["regression"], true);
    assert_eq!(project.marked(), ["main.calls()"]);
}

#[test]
fn r443_check_fails_on_a_passing_test_without_a_mark_and_writes_nothing() {
    let project = Project::new("r443_check", ADDS);
    let run = project.run(&["+check"]);
    assert_code(&run, 1);
    assert_eq!((run.count("passed"), run.count("unmarked")), (1, 1));
    assert_eq!(project.marks(), None);
    assert_code(&project.run(&[]), 0);
    assert_code(&project.run(&["+check"]), 0);
}

#[test]
fn r443_marks_in_any_order_count_and_another_line_is_an_error_before_a_test_runs() {
    let project = Project::new("r443_lines", &format!("{ADDS}{KEEPS}"));
    assert_code(&project.run(&[]), 0);
    let marks = project.marks().expect("there are marks");
    let backwards: String = marks.lines().rev().map(|line| format!("{line}\n")).collect();
    project.file_write(MARKS_FILE, &format!("{backwards}0000000000000000 main main.adds()\n{backwards}"));
    assert_code(&project.run(&[]), 0);
    assert_eq!(project.marks().as_deref(), Some(marks.as_str()));
    let conflict = format!("<<<<<<< HEAD\n{marks}");
    project.file_write(MARKS_FILE, &conflict);
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert!(run.stderr.contains("passed_tests.txt:1:1: error[marks]"), "{}", run.stderr);
    assert_eq!(run.tests().count(), 0);
    assert_eq!(project.marks(), Some(conflict));
}

const OTHER: &str = "scope other;\npub const used: u32 = 1;\n";
const OTHER_IMPORTED: &str = "const other := scope \"other\";\nconst used := other.used;\n";

#[test]
fn r443_a_test_of_a_file_that_its_program_loads_no_more_is_missing() {
    let project = Project::new("r443_unloaded", &format!("{OTHER_IMPORTED}{ADDS}"));
    project.file_write("other.nl", &format!("{OTHER}{KEEPS}"));
    let run = project.run(&[]);
    assert_code(&run, 0);
    assert_eq!(run.outcomes(), ["main.adds()=passed", "other.keeps()=passed"]);
    project.main_write(ADDS);
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.adds()=passed", "other.keeps()=missing"]);
}

#[test]
fn r443_each_program_of_a_project_judges_its_own_marks() {
    let project = Project::new("r443_programs", &format!("{OTHER_IMPORTED}{ADDS}"));
    project.file_write("other.nl", &format!("{OTHER}{KEEPS}const main := fn() {{ }};\n"));
    assert_code(&project.run(&[]), 0);
    assert_code(&project.run_file("other.nl", "json", &[]), 0);
    assert_eq!(project.marked(), ["main.adds()", "other.keeps()", "other.keeps()"]);
    let run = project.run_file("other.nl", "json", &[]);
    assert_eq!((run.count("passed"), run.count("missing"), run.count("elsewhere")), (1, 0, 2));
    let short = project.run_file("other.nl", "short", &[]);
    assert!(short.stderr.contains("the marks of `main` are judged by their own runs"), "{}", short.stderr);
    // Without its root's file a program has no run of its own, so the next one judges its marks.
    project.file_remove("main.nl");
    let run = project.run_file("other.nl", "json", &[]);
    assert_code(&run, 1);
    assert_eq!((run.count("missing"), run.count("elsewhere")), (2, 0));
}

#[test]
fn r443_a_moved_root_takes_its_marks_along() {
    let project = Project::new("r443_moved", ADDS);
    assert_code(&project.run(&[]), 0);
    project.file_remove("main.nl");
    project.file_write("app.nl", &format!("scope app;\n{ADDS}const main := fn() {{ }};\n"));
    assert_code(&project.run_file("app.nl", "json", &[]), 0);
    assert_eq!(project.marked(), ["app.adds()"]);
}

#[test]
fn r443_a_test_that_is_renamed_and_broken_at_once_is_missing_under_its_former_name() {
    let project = Project::new("r443_renamed_changed", ADDS);
    assert_code(&project.run(&[]), 0);
    project.main_write(&ADDS_BROKEN.replace("adds", "sums"));
    let run = project.run(&[]);
    assert_code(&run, 1);
    assert_eq!(run.outcomes(), ["main.sums()=failed", "main.adds()=missing"]);
}

#[test]
fn r443_one_mark_stands_for_every_kind_and_the_repro_names_the_one_that_failed() {
    let project = Project::new("r443_kinds", ADDS);
    assert_code(&project.run(&["release"]), 0);
    project.main_write(ADDS_BROKEN);
    let run = project.run(&["debug"]);
    assert_code(&run, 1);
    let failed = run.test("main.adds()");
    assert_eq!(failed["regression"], true);
    let repro = failed["repro"].as_str().expect("a failure names its line");
    assert!(repro.starts_with("nya test "), "{repro}");
    assert!(repro.ends_with(" debug -only 'main.adds()'"), "{repro}");
}

#[test]
fn r443_what_a_run_says_and_writes_is_the_same_at_any_number_of_threads() {
    let copies = ["a", "b", "c", "d", "e", "f"];
    let source: String = copies.iter().map(|copy| ADDS.replace("adds", copy)).collect();
    let project = Project::new("r443_threads", &format!("{source}{ADDS_BROKEN}"));
    let said = |threads: &str| {
        let run = project.run(&["-compiler_threads", threads]);
        assert_code(&run, 1);
        (run.tests().cloned().collect::<Vec<Value>>(), project.marks())
    };
    let (first, marks) = said("1");
    assert_eq!(marks.as_deref().map(|marks| marks.lines().count()), Some(copies.len()));
    let (second, marks_second) = said("8");
    assert_eq!((first, marks), (second, marks_second));
}
