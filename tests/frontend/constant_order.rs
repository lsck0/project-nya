//! `crates/frontend/src/constant_order.rs`: constants that read each other in a chain of any length, R-070, and those
//! that need themselves, R-198.

use frontend::database::{SourceText, supported};
use frontend::diagnostic::Code;
use frontend::interpret::Cause;
use fuzz::generate_body::declared;

use super::interpret::constants::{TYPES, cause, evaluated, labels, pairs, program, reported, value};

/// The cycle is one error at its smallest constant, whichever constant is asked first, and a constant that reads one of
/// the cycle has no report of its own.
#[test]
fn a_cycle_through_values_is_reported_once_wherever_it_is_entered() {
    let source = "const first: Point = .{ x = 1, y = through(3) };\n\n\
                  const through := fn(n: u8) -> u8 {\n    return n + second.y;\n};\n\n\
                  const second: Point = .{ x = third.x, y = 1 };\n\n\
                  const third: Point = first;\n\n\
                  const outside: Point = second;\n";
    for entered in ["first", "second", "third", "outside"] {
        let database = program(source);
        let _ = evaluated(&database, entered);
        for name in ["first", "second", "third"] {
            assert_eq!(cause(&database, name), Cause::NeedsItself, "{name}, entered at {entered}");
        }
        assert_eq!(cause(&database, "outside"), Cause::Broken(declared(&database, "second")), "entered at {entered}");
        let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
        assert_eq!(diagnostic.code, Code::NeedsItself);
        assert_eq!(
            diagnostic.message,
            "`first` needs itself to be computed: `first` needs `second`, `second` needs `third`, \
             `third` needs `first`"
        );
        let expected = pairs(&[
            ("`first` needs `second` here, in `through`", "second"),
            ("`second` needs `third` here", "third"),
            ("`third` needs `first` here", "first"),
        ]);
        assert_eq!(labels(&database, diagnostic), expected);
    }
}

#[test]
fn a_constant_may_need_itself_alone_and_a_read_that_never_runs_needs_nothing() {
    let database = program(
        "const alone: Point = .{ x = alone.x, y = 1 };\n\n\
         const chosen: Point = .{ x = choose(true), y = 1 };\n\n\
         const choose := fn(short: b8) -> u32 {\n    if short { return 3; }\n    return chosen.x;\n};\n",
    );
    assert_eq!(value(&database, "chosen").bytes()[..4], [3, 0, 0, 0]);
    let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
    assert_eq!(diagnostic.message, "`alone` needs itself to be computed: `alone` needs `alone`");
}

/// The constants of a chain are evaluated from its end, so its length is no depth of the thread's stack.
#[test]
fn a_long_chain_of_constants_evaluates() {
    const LINKS: u32 = 5_000;
    let mut constants = String::new();
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = c{}.x, y = 1 }};\n\n", link + 1));
    }
    constants.push_str(&format!("const c{LINKS}: Point = .{{ x = 9, y = 1 }};\n"));
    let database = program(&constants);
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "c0").bytes()[..4], [9, 0, 0, 0]);
}

/// The names of these constants lead around in a circle through `at`, though no evaluation does: each reads the next.
#[test]
fn a_long_chain_through_one_function_evaluates() {
    const LINKS: u32 = 3_000;
    let mut constants = "const at := fn(n: u32) -> u32 {\n".to_owned();
    for link in 1..LINKS {
        constants.push_str(&format!("    if n == {link} {{ return c{link}.x; }}\n"));
    }
    constants.push_str("    return 9;\n};\n\n");
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = at({}), y = 1 }};\n\n", link + 1));
    }
    let database = program(&constants);
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "c0").bytes()[..4], [9, 0, 0, 0]);
}

/// A count is read before the program's constants have an order. The bodies are too many for one thread's stack.
#[test]
fn a_count_over_a_long_chain_evaluates() {
    const LINKS: u32 = 5_000;
    let mut constants = "const at := fn(n: u32) -> u64 {\n".to_owned();
    for link in 1..LINKS {
        constants.push_str(&format!("    if n == {link} {{ return c{link}; }}\n"));
    }
    constants.push_str("    return 9;\n};\n\n");
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: u64 = at({});\n\n", link + 1));
    }
    constants.push_str("const Held := struct {\n    items: u8[c1];\n};\n\nconst held: Held = .{ items = .{} };\n");
    let database = program(&constants);
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "held").bytes().len(), 9);
}

#[test]
fn a_long_cycle_is_one_error() {
    const LINKS: u32 = 5_000;
    let mut constants = String::new();
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = c{}.x, y = 1 }};\n\n", (link + 1) % LINKS));
    }
    let database = program(&constants);
    let [diagnostic] = &reported(&database)[..] else { panic!("one error") };
    assert_eq!(diagnostic.code, Code::NeedsItself);
    assert!(diagnostic.message.starts_with("`c0` needs itself to be computed: `c0` needs `c1`, `c1` needs `c2`"));
    assert_eq!(diagnostic.labels.len(), LINKS as usize);
}

/// Edits that close a cycle, open it and close a smaller one leave what a program read fresh gives.
#[test]
fn a_cycle_comes_and_goes_with_an_edit() {
    let source = |third: &str| {
        format!(
            "const first: Point = .{{ x = second.x, y = 1 }};\n\n\
             const second: Point = .{{ x = third.x, y = 1 }};\n\n\
             const third: Point = .{{ x = {third}, y = 1 }};\n"
        )
    };
    let (around, open, smaller) = (source("first.x"), source("4"), source("second.x"));
    let mut edited = program("");
    let path = edited.path(edited.files()[0]).to_path_buf();
    for (constants, errors) in [(&around, 1), (&open, 0), (&smaller, 1), (&around, 1), (&open, 0)] {
        let text = format!("{TYPES}{constants}");
        edited.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(text.into_bytes())]);
        let fresh = program(constants);
        assert_eq!(reported(&edited).len(), errors, "{constants}");
        assert_eq!(reported(&edited), reported(&fresh), "{constants}");
        for name in ["first", "second", "third"] {
            let [after_edits, alone] = [&edited, &fresh].map(|database| evaluated(database, name).outcome.ok());
            assert_eq!(after_edits, alone, "{name} of {constants}");
        }
    }
}

/// A cycle that leads through a function whose body also holds a form of a later phase, before or after the use that
/// closes the cycle, has one answer, whichever declaration is asked first, and an edit that takes the form away leaves
/// the cycle's one error.
#[test]
fn a_cycle_beside_a_form_of_a_later_phase_has_one_answer() {
    const FORM: &str = "    asm(.x86_64) { \"nop\" }\n";
    let values = "const first: Point = .{ x = through(1), y = 1 };\n\n\
                  const through := fn(n: u32) -> u32 {\nBEFORE    let read := first.x;\nAFTER    return n + read;\n};\n";
    let signatures = "const first := through(1);\n\n\
                      const through := fn(n: u64) -> u64 {\nBEFORE    let held: u8[first] = ---;\nAFTER    return n;\n};\n";
    for (source, place) in [(values, "BEFORE"), (values, "AFTER"), (signatures, "BEFORE"), (signatures, "AFTER")] {
        let clean = source.replace(place, "").replace("BEFORE", "").replace("AFTER", "");
        let waiting = source.replace(place, FORM).replace("BEFORE", "").replace("AFTER", "");
        let answer = |entered: Option<&str>| {
            let mut database = program(&waiting);
            if let Some(name) = entered {
                let declaration = declared(&database, name).declaration(&database);
                let _met = supported(|| database.declaration_signature(declaration));
                let _met = supported(|| database.body_check(declaration));
            }
            let file = database.files()[0];
            let checked = database.file_check(file);
            let path = database.path(file).to_path_buf();
            database.apply_edit(&[path], vec![SourceText::read(format!("{TYPES}{clean}").into_bytes())]);
            (checked, reported(&database))
        };
        let (checked, edited) = answer(None);
        assert!(!checked.0.is_empty() || checked.1.is_some(), "the cycle or the form is reported: {waiting}");
        assert_eq!(edited.len(), 1, "the cycle is one error once the form is gone: {edited:?}");
        assert_eq!(edited, reported(&program(&clean)));
        for entered in ["first", "through"] {
            assert_eq!(answer(Some(entered)), (checked.clone(), edited.clone()), "entered at {entered}: {waiting}");
        }
    }
}
