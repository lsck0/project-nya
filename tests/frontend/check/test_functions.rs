//! The functions tagged `#test`, R-009, and the hash that finds one again under another name, R-443.

use frontend::check::{TestFunction, TestResult};

use crate::query::program;

fn tests_of(source: &str) -> Vec<TestFunction> {
    program(&[("/project/main.nl", &format!("scope main;\n{source}"))]).database.test_functions()
}

#[test]
fn tests_are_the_tagged_functions_by_name_with_what_each_returns() {
    let tests = tests_of(
        "const Other := struct {};\n\
         #test\nconst takes := fn(value: u32) { };\n\
         #test\nconst returns := fn() -> u32 { return 1; };\n\
         #Other\nconst tagged_otherwise := fn() { };\n\
         #test\nconst may_fail := fn() -> Result(void, Other) { return .value({}); };\n\
         #test\nconst adds := fn() { };\n",
    );
    let found: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(found, ["main.adds()", "main.may_fail()", "main.returns()", "main.takes(u32)"]);
    assert_eq!(tests[0].result, TestResult::Nothing);
    assert!(matches!(tests[1].result, TestResult::MayFail(_)), "{:?}", tests[1]);
    assert_eq!(tests[2].result, TestResult::Wrong);
    assert_eq!(tests[3].result, TestResult::TakesArguments);
}

#[test]
fn a_hash_changes_with_the_body_and_with_no_name_comment_or_blank() {
    let hash = |source: &str| tests_of(source)[0].hash;
    let written = hash("#test\nconst adds := fn() { let sum := 1 + 1; };\n");
    let moved = "// Said anew.\n\n#test\nconst sums := fn() {\n    // Two.\n    let sum  :=  1 + 1;\n};\n";
    assert_eq!(hash(moved), written);
    assert_ne!(hash("#test\nconst adds := fn() { let sum := 1 + 2; };\n"), written);
}
