//! Characters, R-100, R-108: what type a literal takes, what each refusal says and writes, and what `char` declares.

use harness::sim::Seed;

use super::super::check::{assert_one_edit, check_error_text, check_run, platform_with_std};

/// The exit code and diagnostics of a function holding `statement`, with a character constant beside it.
fn statement_run(statement: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "scope main;\n\nconst LETTER := 'q';\nconst TYPED: char = 'q';\nconst WIDE: u32 = 'q';\n\n\
         const f := fn(letter: char, byte: u8, word: u32, reached: *char) {{\n    \
         let mut current: char = letter;\n    \
         {statement}\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

/// The exit code and the messages of a file with these declarations.
fn declarations_run(declarations: &str) -> (u8, Vec<String>) {
    let source = format!("scope main;\n\n{declarations}\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages = diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default().to_owned());
    (code, messages.collect())
}

fn assert_clean(statements: &[&str]) {
    for statement in statements {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
}

/// The one error of `statement`, whose message holds `message`.
fn error_of(statement: &str, message: &str) -> serde_json::Value {
    let (code, mut diagnostics) = statement_run(statement);
    assert_eq!((code, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
    let diagnostic = diagnostics.remove(0);
    let text = diagnostic["message"].as_str().unwrap_or_default();
    assert!(text.contains(message), "{statement}: {text}");
    diagnostic
}

#[test]
fn a_character_takes_the_type_of_its_place_and_is_a_char_without_one() {
    assert_clean(&[
        "let taken := 'a'; let same: char = taken;",
        "let taken := ('a'); let same: char = taken;",
        "let taken := LETTER; let same: char = taken;",
        "let taken: char = TYPED;",
        "let wrapped: ?char = 'a';",
        "let wrapped: ?char = LETTER;",
        "let wrapped: ?u8 = 'a';",
        "let taken: u32 = WIDE;",
        "let taken: u8 = 'a';",
        "let taken: u8 = LETTER;",
        "let taken: s8 = 'a';",
        "let taken: u128 = '\\u{10FFFF}';",
        "let taken: u16 = '\\u{FFFF}';",
        "let maybe: ?char = .some('a');",
        "current = 'b';",
        "current = LETTER;",
        "let is_same := byte == 'a';",
        "let code: c_int = 'a'; let is_same := code == 'a' and code != 0;",
        "let sum := word + 'a';",
    ]);
}

#[test]
fn operators_over_characters_fold_to_an_untyped_integer() {
    assert_clean(&[
        "let sum := 'a' + 1; let same: s32 = sum;",
        "let distance: u8 = 'z' - 'a';",
        "let distance: u8 = LETTER - 'a';",
        "let ratio: f32 = 'a' + 0.5;",
        "let is_less: b8 = 'a' < 'b';",
    ]);
    error_of("let next: char = 'a' + 1;", "expected `char`, found");
    error_of("let next: u8 = 'z' * 3;", "`u8`");
}

#[test]
fn a_character_that_does_not_fit_says_why() {
    error_of("let taken: u8 = '\\u{E9}';", "is no ASCII character");
    error_of("let taken: u16 = '\\u{1F600}';", "65535");
    error_of("let taken: b8 = 'a';", "expected `b8`, found a character literal");
    error_of("let taken: String = 'a';", "expected `String`, found a character literal");
    error_of("let taken := 'ab';", "one Unicode scalar value");
    error_of("let taken := '\\q';", "no escape of a character");
    error_of("let taken := '\\x80';", "up to `7F`");
    error_of("let taken := '\\u{DFFF}';", "a Unicode scalar value");
    error_of("let taken := letter + 1;", "`+`");
    error_of("let taken: u8 = letter;", "expected `u8`, found `char`");
}

#[test]
fn a_literal_of_the_wrong_kind_is_rewritten_with_certainty() {
    for (statement, written, replacement) in [
        ("let taken: char = 65;", "65", "'A'"),
        ("let taken: char = 0x27;", "0x27", "'\\''"),
        ("let taken: char = 10;", "10", "'\\n'"),
        ("let taken: f32 = 'a';", "'a'", "97.0"),
    ] {
        let diagnostic = error_of(statement, "expected");
        assert_eq!(assert_one_edit(&diagnostic, written, replacement), "certain", "{statement}");
    }
    for statement in ["let taken: char = 0xD800;", "let taken: char = -1;", "let taken: char = 1.0;"] {
        let diagnostic = error_of(statement, "expected `char`");
        assert!(diagnostic["edits"].as_array().is_none_or(Vec::is_empty), "{statement}: {diagnostic:?}");
    }
}

#[test]
fn a_char_converts_only_through_value_and_from() {
    assert_clean(&[
        "let scalar: u32 = letter.value();",
        "let scalar: u32 = reached.value();",
        "let checked: ?char = char.from(word);",
        "let checked: ?char = char.from(letter.value());",
    ]);
    error_of("let narrow: u8 = letter.value();", "expected `u8`, found `u32`");
    error_of("let made: char = word;", "expected `char`, found `u32`");
}

#[test]
fn characters_compare_with_characters_alone() {
    assert_clean(&[
        "let same: b8 = letter == current;",
        "let same: b8 = letter == 'a';",
        "let same: b8 = 'a' != letter;",
        "let same: b8 = letter == LETTER;",
        "let is_lowercase: b8 = 'a' <= letter and letter <= 'z';",
        "let is_past: b8 = reached > 'z' or letter >= TYPED or letter < '0';",
    ]);
    error_of("let same := letter == 97;", "`==`");
    error_of("let same := letter == word;", "`==`");
    error_of("let same := letter < byte;", "`<`");
}

#[test]
fn a_run_of_characters_holds_its_end_and_walks() {
    assert_clean(&[
        "let run: RangeInclusive(char) = 'a'..='z';",
        "let run: RangeInclusive(char) = letter..='z';",
        "let run: RangeInclusive(char) = LETTER..=letter;",
        "let run: RangeInclusive(u8) = 'a'..='z';",
        "let run: RangeInclusive(u8) = byte..='z';",
        "for found in 'a'..='z' { current = found; }",
        "for found in letter..=current { let same: b8 = found == letter; }",
    ]);
    error_of("for found in letter..current {}", "`char`");
    error_of("for found in 'a'..'z' {}", "`char`");
    error_of("let run := letter..=word;", "takes (`char`, `u32`)");
    error_of("for found in 'a'..='z' { let code: u32 = found; }", "expected `u32`, found `char`");
}

#[test]
fn a_text_walks_as_characters_and_its_bytes_as_a_slice() {
    assert_clean(&[
        "for found in \"text\" { current = found; }",
        "let bytes: Slice(*u8) = \"text\".bytes();",
        "for found in \"text\".bytes() { let value: u8 = found; }",
    ]);
    error_of("for found in \"text\" { let value: u8 = found; }", "expected `u8`, found `char`");
}

#[test]
fn a_constant_at_file_scope_says_why_a_character_does_not_fit() {
    for (declaration, message) in [
        ("const X: u8 = '\\u{E9}';", "is no ASCII character"),
        ("const X: f32 = 'a';", "expected `f32`, found a character literal"),
        ("const X: char = 65;", "expected `char`, found an integer literal"),
        ("const X := 'ab';", "one Unicode scalar value"),
        ("const X := '\\q' + 1;", "no escape of a character"),
    ] {
        let (code, messages) = declarations_run(declaration);
        assert_eq!((code, messages.len()), (1, 1), "{declaration}: {messages:?}");
        assert!(messages[0].contains(message), "{declaration}: {messages:?}");
    }
}

#[test]
fn the_edit_of_a_negated_number_replaces_its_sign() {
    let source = "scope main;\n\nconst ZERO: char = -0;\n";
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(assert_one_edit(&diagnostics[0], "-0", "'\\0'"), "certain");
}

/// The edit replaces the whole path of a constant, not its last name.
#[test]
fn the_edit_of_a_constant_of_the_wrong_kind_replaces_its_path() {
    let csv = "scope main;\n\nconst Csv := struct {};\nconst Csv.MARK := ',';\nconst Csv.CODE := 65;\n";
    for (declaration, path, replacement) in
        [("const X: f32 = Csv.MARK;", "Csv.MARK", "44.0"), ("const X: char = Csv.CODE;", "Csv.CODE", "'A'")]
    {
        let source = format!("{csv}{declaration}\n");
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(assert_one_edit(&diagnostics[0], path, replacement), "certain", "{declaration}");
    }
}

#[test]
fn a_character_is_a_char_first_among_arguments_and_variants() {
    for (declarations, statement) in [
        ("const f := fn(x: $T) -> T { return x; };", "let same: char = f('a');"),
        ("const f := fn(x: u8) -> u8 { return x; };", "let same: u8 = f('a');"),
        ("const Key := union { @implicit letter: char; @implicit code: u32; };", "let key: Key = 'a';"),
    ] {
        let source = format!("{declarations}\nconst g := fn() {{ {statement} }};");
        assert_eq!(declarations_run(&source), (0, Vec::new()), "{source}");
    }
    let (code, messages) = declarations_run("const f := fn(x: u8) {};\nconst g := fn() { f('\\u{E9}'); };");
    assert_eq!((code, messages.len()), (1, 1), "{messages:?}");
    error_of("let mut found := 'a';", "states no type");
}

/// A character in a branch or a tuple waits for the type of its place as any literal does, R-061, and is a `char` where
/// nothing says one.
#[test]
fn a_character_in_a_branch_takes_the_type_of_its_place() {
    assert_clean(&[
        "let taken := if byte == 1 { 'a' } else { 'b' }; let same: char = taken;",
        "let taken: u8 = if byte == 1 { 'a' } else { LETTER };",
        "let taken := if byte == 1 { letter } else { 'b' }; let same: char = taken;",
        "let taken := if byte == 1 { 'a' } else { byte }; let same: u8 = taken;",
        "let taken := if byte == 1 { 'a' } else { .none }; let same: ?char = taken;",
        "let is_same := letter == (if byte == 1 { 'a' } else { 'b' });",
        "let is_same := byte == (if byte == 1 { 'a' } else { 'b' });",
        "let is_same := (if byte == 1 { 'a' } else { 'b' }) == 'a';",
        "let is_same := (if byte == 1 { 'a' } else { 'b' }) == (if byte == 2 { 'a' } else { 'b' });",
        "let sum := word + (if byte == 1 { 'a' } else { 'b' }); let same: u32 = sum;",
        "let sum := 'a' + (if byte == 1 { 1 } else { 2 });",
        "let sum: u8 = 'a' + (if byte == 1 { 1 } else { 2 });",
    ]);
    error_of("let taken: b8 = if byte == 1 { 'a' } else { true };", "found a character literal");
    error_of("let taken := if byte == 1 { letter } else { 65 };", "expected `char`, found an integer literal");
    error_of("let taken: u8 = if byte == 1 { '\\u{E9}' } else { 'b' };", "is no ASCII character");

    let called = |declaration: &str, argument: &str, result: &str| {
        let source = format!(
            "{declaration}\nconst g := fn(c: b8, byte: u8, letter: char) {{ let same: {result} = f({argument}); }};"
        );
        assert_eq!(declarations_run(&source), (0, Vec::new()), "{source}");
    };
    let chosen = "if c { 'a' } else { 'b' }";
    let of_char_and_byte = "const f := fn(x: u8) -> u8 { return x; };\nconst f := fn(x: char) -> char { return x; };";
    let of_one_type = "const f := fn(a: $T, b: T) -> T { return b; };";
    called("const f := fn(x: $T) -> T { return x; };", chosen, "char");
    called("const f := fn(x: u8) -> u8 { return x; };", chosen, "u8");
    called(of_char_and_byte, chosen, "char");
    called(of_char_and_byte, "'a'", "char");
    called(of_char_and_byte, "if c { 'a' } else { byte }", "u8");
    called(of_one_type, &format!("byte, {chosen}"), "u8");
    called(of_one_type, &format!("letter, {chosen}"), "char");
    called("const f := fn(x: (char, u8)) -> u8 { return x.1; };", "('a', 'b')", "u8");
}

/// An operator that does not fold gives an untyped integer over characters too, never a character, R-100.
#[test]
fn a_wrapping_operator_counts_characters_as_their_scalar_values() {
    assert_clean(&[
        "let sum := 'a' +% 'b'; let same: s32 = sum;",
        "let sum := LETTER -% 'a'; let same: s32 = sum;",
        "let sum := 'a' +% 1; let same: s32 = sum;",
        "let sum := 'a' +% (if byte == 1 { 1 } else { 2 }); let same: s32 = sum;",
        "let sum: u8 = 'a' *% 'b';",
        "let sum := byte +% 'a'; let same: u8 = sum;",
        "let sum := -'a'; let same: s32 = sum;",
    ]);
    error_of("let sum: char = 'a' +% 1;", "expected `char`");
    error_of("let sum: char = 'a' +% 'b';", "expected `char`");
    error_of("let sum := letter +% 1;", "no operator `+%` takes `char`");
    error_of("let sum := -letter;", "no operator `-` takes `char`");
    error_of("let sum := ~letter;", "no operator `~` takes `char`");
}

/// `take(csv)` for a shape that asks a constant of `asked`, which `Csv` attaches without a type.
#[test]
fn a_character_constant_meets_a_shape_that_asks_for_a_type_it_has() {
    let messages = |asked: &str| {
        declarations_run(&format!(
            "const Separated := struct {{}};\nconst Separated.MARK: {asked};\nconst Csv := struct {{}};\n\
             const Csv.MARK := ',';\n\
             const take := fn(value: $T)\nrequires T: Separated\n{{ }};\n\
             const f := fn(csv: Csv) {{ take(csv); }};"
        ))
    };
    assert_eq!(messages("char"), (0, Vec::new()));
    assert_eq!(messages("u8"), (0, Vec::new()));
    assert_eq!(messages("b8").0, 1);
}

/// `T.MARK` of a constant without a type is the literal it names, as `Csv.MARK` is.
#[test]
fn an_untyped_constant_of_a_type_parameter_takes_the_type_of_its_place() {
    let source = "const Separated := struct {};\nconst Separated.MARK: u8;\nconst Separated.WIDTH: u64;\n\
                  const Csv := struct {};\nconst Csv.MARK := ',';\nconst Csv.WIDTH := 3;\n\
                  const take := fn(value: $T)\nrequires T: Separated\n{\n    let mark: u8 = T.MARK;\n    \
                  let width: u64 = T.WIDTH;\n    let next: u8 = T.MARK + 1;\n};\n\
                  const f := fn(csv: Csv) { take(csv); };";
    assert_eq!(declarations_run(source), (0, Vec::new()));
}

#[test]
fn a_character_constant_counts_as_its_scalar_value() {
    let source = "const LETTER := 'a';\nconst Row := struct { cells: u8[LETTER]; others: u8[(LETTER)]; };\n\
                  const f := fn(cells: u8[97]) { let row := Row.{ cells = cells, others = cells }; };";
    assert_eq!(declarations_run(source), (0, Vec::new()));
}

#[test]
fn a_run_of_characters_reads_a_pointer_to_one() {
    assert_clean(&[
        "let run: RangeInclusive(char) = reached..='z';",
        "for found in reached..=current { current = found; }",
    ]);
}

/// A `u8` matches a character by its value; the patterns of a `char`, R-212, are P6's.
#[test]
fn a_character_as_a_pattern_matches_a_byte_and_waits_over_a_char() {
    let case_of = |scrutinee: &str, pattern: &str| {
        format!(
            "scope main;\n\nconst LETTER := 'q';\nconst TYPED: char = 'q';\n\
             const f := fn(value: {scrutinee}) {{\n    \
             switch value {{ case {pattern}: {{}}; case _: {{}}; }}\n}};\n"
        )
    };
    for pattern in ["'a'", "('a')", "LETTER", "(LETTER)"] {
        let answer = check_error_text(&platform_with_std(Seed(0)), case_of("u8", pattern).as_bytes());
        assert_eq!(answer, (0, String::new()), "{pattern}");
        let answer = check_error_text(&platform_with_std(Seed(0)), case_of("char", pattern).as_bytes());
        assert_eq!(answer, (2, "nya check: not supported yet: P6\n".to_owned()), "{pattern}");
    }
    for pattern in ["TYPED", "(TYPED)"] {
        let answer = check_error_text(&platform_with_std(Seed(0)), case_of("char", pattern).as_bytes());
        assert_eq!(answer, (2, "nya check: not supported yet: P6\n".to_owned()), "{pattern}");
    }
}

/// A lone character stands for its scalar value where a type is written, as `'a' + 0` does.
#[test]
fn a_lone_character_literal_counts_as_its_scalar_value_in_a_declaration() {
    for declarations in [
        "const Letter := enum u8 { a = 'a'; b = ('b'); };\nconst f := fn(letter: Letter) -> b8 { return letter == .b; };",
        "@niche('a') const Slot := distinct u8;\nconst FIRST: Slot = 'b';",
        "const Row := struct { cells: u8['a']; others: u8[('a')]; };\n\
         const f := fn(cells: u8[97]) { let row := Row.{ cells = cells, others = cells }; };",
        "const f := fn(cells: u8['a']) { let same: u8['a'] = cells; };",
    ] {
        assert_eq!(declarations_run(declarations), (0, Vec::new()), "{declarations}");
    }
    let (code, messages) = declarations_run("const Letter := enum u8 { a = 'ab'; };");
    assert_eq!((code, messages.len()), (1, 1), "{messages:?}");
    assert!(messages[0].contains("one Unicode scalar value"), "{messages:?}");
}

/// R-100, R-108: a number becomes a `char` through `char.from` alone, so no program reaches the field that holds it.
#[test]
fn no_program_builds_a_character_from_its_field() {
    for statement in
        ["let made := char.{ scalar = 0xD800 };", "current.scalar = 0x110000;", "let scalar := letter.scalar;"]
    {
        error_of(statement, "`char` is `@opaque`");
    }
}
