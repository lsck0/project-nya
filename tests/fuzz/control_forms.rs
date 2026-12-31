//! Seeded statements of control forms in one another and behind operators, from `fuzz::control_forms`.

use frontend::diagnostic::FileId;
use frontend::format::format;
use fuzz::control_forms::statement_nested_generate;
use fuzz::grammar::{Agreement, parse_compare};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

/// Both parsers take or refuse a form in another and behind an operator alike, R-007, R-061, R-270, and a program that
/// both take is formatted into one they take too.
#[test]
fn hand_parser_and_grammar_agree_on_forms_in_one_another() {
    let test = SeededTest {
        target: "fuzz",
        name: "control_forms::hand_parser_and_grammar_agree_on_forms_in_one_another",
        seeds_full: 100_000,
    };
    seeded_run(&test, |seed: Seed| {
        let source = statement_nested_generate(&mut Random::from_seed(seed));
        let agreement = parse_compare(source.as_bytes()).map_err(|problem| format!("{problem}:\n{source}"))?;
        if agreement != Agreement::Accepted {
            return Ok(());
        }
        let formatted =
            format(source.as_bytes(), FileId(0), "main").map_err(|_| format!("not formatted:\n{source}"))?;
        match parse_compare(&formatted) {
            Ok(Agreement::Accepted) => Ok(()),
            other => Err(format!("{other:?} once formatted:\n{}", String::from_utf8_lossy(&formatted))),
        }
    });
}

/// The generator writes both kinds, so that agreement on it says something.
#[test]
fn a_nested_statement_is_right_as_often_as_not() {
    const SEEDS: u64 = 1_000;
    let accepted = (0..SEEDS)
        .filter(|&seed| {
            let source = statement_nested_generate(&mut Random::from_seed(Seed(seed)));
            parse_compare(source.as_bytes()) == Ok(Agreement::Accepted)
        })
        .count() as u64;
    assert!((SEEDS / 10..SEEDS * 9 / 10).contains(&accepted), "{accepted} of {SEEDS} are accepted");
}
