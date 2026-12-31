//! Properties over seeded inputs: the lexer and the parser are lossless, a print parses to the same tree, and
//! formatting reaches a fixed point that keeps the tree, on generated programs, mutated ones and any bytes; every
//! generated program formats idempotently, R-004, and the tree-sitter grammar of R-007 knows no operator and no form
//! of `std` and passes its own corpus and highlight assertions; compile time values have one canonical encoding,
//! R-289; declaration copies are position-free; a query's references are the calls a program was written with, R-340,
//! and `nya fix` breaks no program, R-141.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use backend::lower::{module_lower, spirv_compile};
use frontend::database::{Database, SourceText};
use frontend::diagnostic::{Applicability, Code, Diagnostic, Edit, FileId};
use frontend::editor::{HintKinds, HintShown, hints, user_operators};
use frontend::exact::{Form, Number, NumberFault};
use frontend::format::{format, print};
use frontend::lang::{Integer, Scalar};
use frontend::loader::{Layout, Library};
use frontend::query::{definition, name_at, references, symbol_find};
use frontend::rename::{Replacement, name_renamable, rename_replacements};
use frontend::syntax::{SyntaxTree, TokenIndex, TokenKind, lex, name_joined, number_fault, parse};
use fuzz::checkout::{std_reached, std_write};
use fuzz::evaluate::{ExpandCounts, LONG_RUN, Stop, USER_FORMS, expand_compare};
use fuzz::generate::{GenerateOptions, form_name_generate, program_generate};
use fuzz::grammar::{Agreement, parse_compare};
use fuzz::model::first_light_case;
use fuzz::targets::supported_run;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, Random, Seed, SeededTest, SimulatedConsole, SimulatedEnvironment,
    seeded_run,
};
use num_bigint::BigInt;
use num_rational::BigRational;

const INPUT_LENGTH_MAX: u64 = 256;
const PIECE_COUNT_MAX: u64 = 48;
/// Fragments of every token shape and of their edges, joined at random into token-shaped input.
const PIECES: &[&[u8]] = &[
    b"scope",
    b"main",
    b";",
    b" ",
    b"\n",
    b"\t",
    b"\r\n",
    b"//! file",
    b"/// doc",
    b"// note",
    b"//",
    b"/",
    b"0x1.8p3",
    b"1e-9",
    b"0..5",
    b".",
    b"..",
    b"..=",
    b"1_000",
    b"12km",
    b"0755",
    b".5",
    b"5.",
    b"0x1.8",
    b"\"",
    b"\"a\\\"b\"",
    b"\\",
    b"\\  ",
    b"\\u{1F600}",
    b"'",
    b"'a'",
    b"re\"",
    b"f\"{x}\"",
    b":=",
    b":",
    b":>",
    b"=-",
    b"->",
    b"(",
    b")",
    b"{",
    b"}",
    b"[",
    b"]",
    b",",
    b"@lang",
    b"#test",
    b"$T",
    b"pair.1.2",
    b"x!",
    b"\xff",
    b"\xc3",
    b"\xc3\xa9",
    b"\xe2\x82",
    b"\0",
    b"`",
    b"const",
    b"let",
    b"fn",
    b"if",
    b"else",
    b"for",
    b"in",
    b"switch",
    b"case",
    b"struct",
    b"requires",
    b"limit",
    b"return",
    b"|>",
    b"=",
    b"_",
    b"mut",
    b"not ",
    b" with ",
    b"-x",
    b"(a)",
    b" 1.2",
    b" -> fn(x: u32) ",
];

fn input_draw(random: &mut Random) -> Vec<u8> {
    if random.below(2) == 0 {
        let length = random.below(INPUT_LENGTH_MAX + 1);
        return (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
    }
    let count = random.below(PIECE_COUNT_MAX + 1);
    (0..count).flat_map(|_| PIECES[random.below(PIECES.len() as u64) as usize].iter().copied()).collect()
}

/// Every token's bytes concatenate to the input, starts never go back, and exactly the last token is `Eof`.
fn lossless_check(input: &[u8]) -> Result<(), String> {
    let tokens = lex(input);
    let joined: Vec<u8> =
        (0..tokens.count()).flat_map(|token| tokens.written(TokenIndex(token), input)).copied().collect();
    if joined != input {
        return Err(format!("texts {joined:?} differ from input {input:?}"));
    }
    if tokens.kinds.len() != tokens.starts.len() || tokens.starts.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(format!("starts {:?} are not increasing for input {input:?}", tokens.starts));
    }
    let eof_count = tokens.kinds.iter().filter(|kind| **kind == TokenKind::Eof).count();
    if eof_count != 1 || tokens.kinds.last() != Some(&TokenKind::Eof) {
        return Err(format!("Eof is not the one last token for input {input:?}"));
    }
    Ok(())
}

#[test]
fn lex_lossless() {
    let test = SeededTest { target: "properties", name: "lex_lossless", seeds_full: 10_000 };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        lossless_check(&input_draw(&mut random))
    });
}

/// The bytes a number token is drawn from: digits of every base, its prefixes, exponents, `_`, `.`, signs and a suffix.
const NUMBER_BYTES: &[u8] = b"0011577899afF_xobepEP.+-km";
const NUMBER_LENGTH_MAX: u64 = 10;

/// R-262's forms read by splitting the text at its exponent and its `.`, the oracle of `number_fault`'s scan.
fn number_is_literal(text: &str) -> bool {
    let digits = |text: &str, radix: u32| {
        !text.is_empty()
            && text.split('_').all(|part| !part.is_empty() && part.chars().all(|digit| digit.is_digit(radix)))
    };
    let float = |text: &str, radix: u32, exponent: [char; 2]| {
        let (mantissa, power) = text.split_once(exponent).map_or((text, None), |(left, right)| (left, Some(right)));
        let (whole, fraction) = mantissa.split_once('.').map_or((mantissa, None), |(left, right)| (left, Some(right)));
        let power_valid = power.is_none_or(|power| digits(power.strip_prefix(['+', '-']).unwrap_or(power), 10));
        let zero_leads = radix == 10 && whole.len() > 1 && whole.starts_with('0');
        let power_present = radix == 10 || fraction.is_none() || power.is_some();
        digits(whole, radix)
            && fraction.is_none_or(|text| digits(text, radix))
            && power_valid
            && power_present
            && !zero_leads
    };
    match text.as_bytes() {
        [b'0', b'x', ..] => float(&text[2..], 16, ['p', 'P']),
        [b'0', b'o', ..] => digits(&text[2..], 8),
        [b'0', b'b', ..] => digits(&text[2..], 2),
        _ => float(text, 10, ['e', 'E']),
    }
}

#[test]
fn number_literals_parse_or_give_one_error_in_the_token() {
    let test = SeededTest {
        target: "properties",
        name: "number_literals_parse_or_give_one_error_in_the_token",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let mut text = random.below(10).to_string();
        for _ in 0..random.below(NUMBER_LENGTH_MAX) {
            text.push(char::from(NUMBER_BYTES[random.below(NUMBER_BYTES.len() as u64) as usize]));
        }
        let literal = number_is_literal(&text);
        if number_fault(text.as_bytes()).is_none() != literal {
            return Err(format!("{text}: the oracle says {literal}, the scan {:?}", number_fault(text.as_bytes())));
        }
        if lex(text.as_bytes()).items(text.as_bytes()).filter(|token| token.kind != TokenKind::Eof).count() != 1 {
            return Ok(());
        }
        // A `.` before or after the number that misses its digit is the number's, and still one error.
        let (dot_leads, dot_trails) = (random.below(4) == 0, random.below(4) == 0);
        let written = format!("{}{text}{}", if dot_leads { "." } else { "" }, if dot_trails { "." } else { "" });
        let literal = literal && !dot_leads && !dot_trails;
        let contexts = [("", ";"), ("f(", ", 1);"), ("x > ", " and y;")];
        let (before, after) = contexts[random.below(contexts.len() as u64) as usize];
        let prefix = format!("scope main;\nconst value := {before}");
        let source = format!("{prefix}{written}{after}\n");
        let diagnostics = parse(source.as_bytes(), FileId(0), "main").diagnostics;
        let inside = |at: u32| (prefix.len()..prefix.len() + written.len()).contains(&(at as usize));
        let one = match diagnostics.as_slice() {
            [] if literal => return Ok(()),
            [one] if !literal && one.code == Code::LiteralInvalid && inside(one.labels[0].span.start) => one,
            others => return Err(format!("{source}, a literal: {literal}, gives {others:?}")),
        };
        // Each edit is a fix of its own: a leading zero has one for the decimal and one for the octal.
        for edit in &one.edits {
            let mut fixed = source.clone();
            fixed.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
            let left = parse(fixed.as_bytes(), FileId(0), "main").diagnostics;
            if !left.is_empty() {
                return Err(format!("the fix of {source} writes {fixed}, which gives {left:?}"));
            }
        }
        Ok(())
    });
}

#[test]
fn parse_lossless() {
    let test = SeededTest { target: "properties", name: "parse_lossless", seeds_full: 10_000 };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let input = if random.below(4) == 0 {
            program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD).source
        } else {
            input_draw(&mut random)
        };
        frontend::format::lossless_check(&input).map_err(|problem| format!("{problem} for input {input:?}"))
    });
}

#[test]
fn parse_print_parse_equal() {
    let test = SeededTest { target: "properties", name: "parse_print_parse_equal", seeds_full: 2_000 };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let input = if random.below(2) == 0 {
            program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD).source
        } else {
            input_draw(&mut random)
        };
        let tree = parse(&input, FileId(0), "main");
        let printed = print(&tree, &input)?;
        let again: SyntaxTree = parse(&printed, FileId(0), "main");
        if again != tree {
            return Err(format!("the print of {input:?} parses to another tree"));
        }
        Ok(())
    });
}

/// Formats `input`, which must not be refused, and checks the output formats to itself.
fn format_stable(input: &[u8]) -> Result<(), String> {
    let shown = || format!("{input:?}");
    let output = format(input, FileId(0), "main").map_err(|refusal| format!("{refusal}: {}", shown()))?;
    let again = format(&output, FileId(0), "main").map_err(|refusal| format!("{refusal} again: {}", shown()))?;
    if again != output {
        let once = String::from_utf8_lossy(&output).into_owned();
        let twice = String::from_utf8_lossy(&again).into_owned();
        let line = once.lines().zip(twice.lines()).position(|(left, right)| left != right).unwrap_or(0);
        let context = |text: &str| text.lines().skip(line.saturating_sub(2)).take(5).collect::<Vec<_>>().join("\n");
        return Err(format!(
            "formatting {} twice differs at line {line}:\n{}\n----\n{}",
            shown(),
            context(&once),
            context(&twice)
        ));
    }
    Ok(())
}

#[test]
fn format_idempotent() {
    let test = SeededTest { target: "properties", name: "format_idempotent", seeds_full: 10_000 };
    seeded_run(&test, |seed: Seed| {
        let input = program_generate(seed, &GenerateOptions::STANDARD).source;
        let tree = parse(&input, FileId(0), "main");
        let messages: Vec<&str> = tree.diagnostics.iter().map(|item| item.message.as_str()).collect();
        if !messages.is_empty() {
            return Err(format!("the generated program reports {messages:?}:\n{}", String::from_utf8_lossy(&input)));
        }
        format_stable(&input)?;
        let (code, once) = format_once(&input);
        let expected = format(&input, FileId(0), "main").map_err(|refusal| refusal.to_string())?;
        if code != 0 || once != expected {
            return Err(format!("nya format exits {code} or writes other than the formatter gives"));
        }
        Ok(())
    });
}

/// A generated program with one seeded mutation: a byte range deleted, or a token-shaped piece inserted.
fn program_mutated(random: &mut Random) -> Vec<u8> {
    let mut program = program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD).source;
    let at = random.below(program.len() as u64 + 1) as usize;
    if random.below(2) == 0 {
        let end = (at + random.below(8) as usize + 1).min(program.len());
        program.drain(at..end);
    } else {
        let piece = PIECES[random.below(PIECES.len() as u64) as usize];
        program.splice(at..at, piece.iter().copied());
    }
    program
}

/// Any input formats, a statement with a syntax error kept as written, and its output formats to itself, R-004.
#[test]
fn format_never_refuses_and_is_idempotent_on_any_input() {
    let test = SeededTest {
        target: "properties",
        name: "format_never_refuses_and_is_idempotent_on_any_input",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let input = if random.below(2) == 0 { program_mutated(&mut random) } else { input_draw(&mut random) };
        format_stable(&input)
    });
}

/// One mutated input in `PARSERS_SKIPPED_SHARE` at most may be one an open question of `TODO.md` excuses, 10 in 100,000
/// measured, and one in `PARSERS_ACCEPTED_SHARE` at least must still parse, two in five measured, so the outlines
/// are compared and not the refusals alone.
const PARSERS_SKIPPED_SHARE: u64 = 1_000;
const PARSERS_ACCEPTED_SHARE: u64 = 4;
/// Below this many mutated inputs, a replayed seed, the shares say nothing.
const PARSERS_SHARED_INPUTS_MIN: u64 = 1_000;

/// The hand parser and the tree-sitter grammar agree, R-007: every generated program is accepted by both with equal
/// outlines, and a mutated one is accepted alike or refused by both, but for the open questions' inputs.
#[test]
fn hand_parser_and_grammar_agree_on_generated_and_mutated_programs() {
    let test = SeededTest {
        target: "properties",
        name: "hand_parser_and_grammar_agree_on_generated_and_mutated_programs",
        seeds_full: 10_000,
    };
    let shown = |input: &[u8], problem: String| format!("{problem}:\n{}", String::from_utf8_lossy(input));
    let mut counts: BTreeMap<Agreement, u64> = BTreeMap::new();
    seeded_run(&test, |seed: Seed| {
        let program = program_generate(seed, &GenerateOptions::STANDARD).source;
        match parse_compare(&program) {
            Ok(Agreement::Accepted) => {}
            Ok(other) => return Err(shown(&program, format!("the generated program is {other:?}"))),
            Err(problem) => return Err(shown(&program, problem)),
        }
        let name = format!("scope main;\nconst {} := f;\n", form_name_generate(&mut Random::from_seed(seed)));
        match parse_compare(name.as_bytes()) {
            Ok(Agreement::Accepted) => {}
            other => return Err(shown(name.as_bytes(), format!("the name of a form is {other:?}"))),
        }
        let mutated = program_mutated(&mut Random::from_seed(seed));
        let agreement = parse_compare(&mutated).map_err(|problem| shown(&mutated, problem))?;
        *counts.entry(agreement).or_default() += 1;
        Ok(())
    });
    let inputs: u64 = counts.values().sum();
    if inputs < PARSERS_SHARED_INPUTS_MIN {
        return;
    }
    let skipped: u64 = counts.iter().filter(|(agreement, _)| agreement.is_skip()).map(|(_, count)| count).sum();
    assert!(skipped * PARSERS_SKIPPED_SHARE <= inputs, "{skipped} of {inputs} inputs skipped: {counts:?}");
    let accepted = counts.get(&Agreement::Accepted).copied().unwrap_or(0);
    assert!(accepted * PARSERS_ACCEPTED_SHARE >= inputs, "{accepted} of {inputs} inputs accepted: {counts:?}");
}

const GRAMMAR_DIRECTORY: &str = "editors/tree-sitter-nya";
/// The directories whose every source file the grammar parses, R-007.
const SOURCE_DIRECTORIES: &[&str] = &["lib/std", "lib/language", "examples"];

/// Runs the `tree-sitter` CLI in the grammar's directory, its compiled parser kept under the test's target directory:
/// its standard output on success, its output and exit code otherwise.
fn tree_sitter_run(platform: &Platform, arguments: &[String]) -> Result<String, String> {
    let grammar = Path::new(env!("CARGO_MANIFEST_DIR")).join(GRAMMAR_DIRECTORY);
    tree_sitter_run_in(platform, &grammar, &Path::new(env!("CARGO_TARGET_TMPDIR")).join("tree-sitter"), arguments)
}

/// Runs the `tree-sitter` CLI in `directory`, its compiled parsers kept in `libraries`: its standard output on
/// success, its output and exit code otherwise. Two grammar directories never share `libraries`: two first compilations
/// into one share a lock file, which the one that ends first removes under the other.
fn tree_sitter_run_in(
    platform: &Platform,
    directory: &Path,
    libraries: &Path,
    arguments: &[String],
) -> Result<String, String> {
    let command = ProcessCommand {
        program: PathBuf::from("tree-sitter"),
        arguments: arguments.to_vec(),
        directory: Some(directory.to_owned()),
        environment: vec![("TREE_SITTER_LIBDIR".to_owned(), libraries.to_string_lossy().into_owned())],
    };
    let output = platform.processes.run(&command).map_err(|error| format!("tree-sitter did not run: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    match output.code {
        Some(0) => Ok(stdout),
        code => Err(format!("exit {code:?}: {stdout}{}", String::from_utf8_lossy(&output.stderr))),
    }
}

/// Writes the fixture `name` under the test's target directory and parses it with the grammar's parser.
fn fixture_parse(platform: &Platform, name: &str, source: &str) -> Result<String, String> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("r007").join(format!("{name}.nl"));
    platform.files.write(&path, source.as_bytes()).map_err(|error| format!("{name} is not written: {error}"))?;
    tree_sitter_run(platform, &["parse".to_owned(), path.to_string_lossy().into_owned()])
}

/// The grammar's parser, generated from `grammar.js` as it stands and compiled by one first parse, once per run, so
/// the tests never build it at once.
fn grammar_generated(platform: &Platform) {
    static GENERATED: OnceLock<Result<String, String>> = OnceLock::new();
    let generated = GENERATED.get_or_init(|| {
        tree_sitter_run(platform, &["generate".to_owned()])?;
        fixture_parse(platform, "first", "scope first;\n")
    });
    if let Err(error) = generated {
        panic!("the grammar's parser is not built: {error}");
    }
}

/// The tree the grammar gives `source`, with every position dropped, so two sources of one shape give one text. A
/// tree with an error or a missing node fails the test.
fn tree_shape(platform: &Platform, name: &str, source: &str) -> String {
    grammar_generated(platform);
    let tree = fixture_parse(platform, name, source).unwrap_or_else(|error| panic!("{name} does not parse: {error}"));
    assert!(!tree.contains("(ERROR") && !tree.contains("(MISSING"), "{name} has an error node: {tree}");
    let mut shape = String::new();
    let mut depth = 0_u32;
    for character in tree.chars() {
        match character {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => shape.push(character),
            _ => {}
        }
    }
    shape.split_whitespace().filter(|word| *word != "-").collect::<Vec<_>>().join(" ")
}

/// How often each node kind stands in a shape.
fn node_kind_counts(shape: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for piece in shape.split('(').skip(1) {
        let kind: String =
            piece.chars().take_while(|character| character.is_alphanumeric() || *character == '_').collect();
        *counts.entry(kind).or_insert(0) += 1;
    }
    counts
}

fn chain_source(chain: &str) -> String {
    format!("scope chains;\n\nconst a := fn(w: u32, x: u32, y: u32, z: u32) -> u32 {{\n    return {chain};\n}};\n")
}

#[test]
fn r007_grammar_keeps_every_chain_flat_whatever_its_operators() {
    let platform = Platform::real();
    let mixed = tree_shape(&platform, "mixed", &chain_source("w + x * y - z"));
    let reversed = tree_shape(&platform, "reversed", &chain_source("w * x + y * z"));
    assert_eq!(mixed, reversed, "no precedence group shapes a chain");
    let unknown = tree_shape(&platform, "unknown", &chain_source("w <+> x <+> y <+> z"));
    assert_eq!(mixed, unknown, "an operator no grammar rule names parses as `+` does");
}

/// The operator the fixture adds to `language/core`, in the form `language/core` declares its own.
const FIXTURE_OPERATOR: &str =
    "@precedence(.add) @intrinsic(\"u32.add\") pub const u32.(_ <+> _): fn(left: u32, right: u32) -> u32;\n";

/// A file using the fixture's operator, or `+` in its place.
fn operator_use_source(operator: &str) -> String {
    format!("scope main;\n\nconst sum := fn(left: u32, right: u32) -> u32 {{\n    return left {operator} right;\n}};\n")
}

/// A simulated platform holding the checkout's `std/` at `/toolchain/std`, under `NYA_LIB`, with `core_added`
/// appended to `language/core.nl`.
fn platform_with_std_core_added(core_added: &str) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), "/toolchain".to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    let std = Path::new("/toolchain/std");
    std_write(platform.files.as_ref(), std);
    let core = Path::new("/toolchain/language/core.nl");
    let mut bytes = platform.files.read(core).expect("the simulated file system holds language/core.nl");
    bytes.extend_from_slice(core_added.as_bytes());
    platform.files.write(core, &bytes).expect("the simulated file system writes");
    platform
}

/// `nya check` of `source` at `/project/main.nl` on `platform`: the exit code and the standard output.
fn check_output(platform: &Platform, source: &str) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new("/project/main.nl"), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["check", "/project/main.nl", "-format", "json"].map(str::to_owned), &platform);
    (code, String::from_utf8_lossy(&console.output()).into_owned())
}

#[test]
fn r007_std_core_operator_fixture_needs_no_grammar_change() {
    let platform = Platform::real();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let core = platform.files.read(&root.join("lib/language/core.nl")).expect("language/core.nl reads");
    let core_fixture = format!("{}{FIXTURE_OPERATOR}", String::from_utf8_lossy(&core));
    tree_shape(&platform, "core_fixture", &core_fixture);
    assert_eq!(
        tree_shape(&platform, "operator_use", &operator_use_source("<+>")),
        tree_shape(&platform, "plus_use", &operator_use_source("+")),
        "the new operator's use parses as `+`'s does"
    );
    let added = platform_with_std_core_added(FIXTURE_OPERATOR);
    let (code, output) = check_output(&added, &operator_use_source("<+>"));
    assert_eq!(code, 0, "the hand parser and the checker take the operator `language/core` adds: {output}");
    let unchanged = platform_with_std_core_added("");
    let (code, output) = check_output(&unchanged, &operator_use_source("<+>"));
    assert_eq!(code, 1, "without the fixture's declaration, `<+>` resolves to nothing: {output}");
}

#[test]
fn r007_grammar_parses_new_word_forms_and_literal_holes() {
    let platform = Platform::real();
    let forms = "scope forms;\n\nconst send := fn() {};\n\nconst main := fn() {\n    retry 3 {\n        send();\n    }\n    \
retry 3 times {\n        send();\n    } otherwise {\n        send();\n    }\n    guarded {\n        retry 1 {\n            \
send();\n        }\n    }\n};\n";
    tree_shape(&platform, "forms", forms);
    let word_form = |word: &str| {
        format!(
            "scope forms;\n\nconst send := fn() {{}};\n\nconst main := fn() {{\n    {word} 3 {{\n        send();\n    }}\n}};\n"
        )
    };
    assert_eq!(
        tree_shape(&platform, "retry", &word_form("retry")),
        tree_shape(&platform, "again", &word_form("again")),
        "`retry` parses as the generic `word {{block}}` sequence an unknown word does"
    );
    let literal = |name: &str, text: &str| {
        let source = format!("scope holes;\n\nconst x: u32 = 1;\nconst y: u32 = 2;\nconst a := f\"{text}\";\n");
        node_kind_counts(&tree_shape(&platform, name, &source))
    };
    let plain = literal("plain", "a xyz b");
    let one = literal("one", "a {x} b");
    let two = literal("two", "a {x} b {y} c");
    let braces = literal("braces", "a {{x}} b");
    let count = |counts: &BTreeMap<String, usize>, kind: &str| counts.get(kind).copied().unwrap_or(0);
    let hole_kinds: Vec<&String> = one.keys().filter(|kind| one[*kind] > count(&plain, kind)).collect();
    assert!(!hole_kinds.is_empty(), "a hole is a node: {one:?} against {plain:?}");
    for kind in &hole_kinds {
        let base = count(&plain, kind);
        let added = one[*kind] - base;
        assert_eq!(count(&two, kind), base + 2 * added, "two holes give two `{kind}` nodes");
    }
    let opened: Vec<&&String> = hole_kinds.iter().filter(|kind| count(&plain, kind) == 0).collect();
    assert!(!opened.is_empty(), "a hole is a node kind no plain literal holds: {one:?} against {plain:?}");
    for kind in opened {
        assert_eq!(count(&braces, kind), 0, "`{{{{` opens no hole, so no `{kind}` node: {braces:?}");
    }
}

/// Every source file, `.nl` or `.ni`, under `path`, leaving out a project's generated `out/`: a path the file system
/// refuses to list as not a directory is a file.
fn source_files(platform: &Platform, path: &Path, found: &mut Vec<PathBuf>) {
    match platform.files.read_dir(path) {
        Ok(entries) => {
            for entry in entries.iter().filter(|entry| entry.file_name().is_none_or(|name| name != "out")) {
                source_files(platform, entry, found);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
            if path.extension().is_some_and(|extension| extension == "nl" || extension == "ni") {
                found.push(path.to_path_buf());
            }
        }
        Err(error) => panic!("{} lists: {error}", path.display()),
    }
}

#[test]
fn r007_grammar_parses_every_std_and_example_file() {
    let platform = Platform::real();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    for directory in SOURCE_DIRECTORIES {
        let directory = root.join(directory);
        assert!(platform.files.exists(&directory), "{} exists", directory.display());
        source_files(&platform, &directory, &mut paths);
    }
    paths.sort();
    assert!(paths.iter().any(|path| path.starts_with(root.join("lib/std"))), "std holds a source file: {paths:?}");
    for path in &paths {
        let source = platform.files.read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
        let relative = path.strip_prefix(root).expect("a path under the repository");
        let name = relative.to_string_lossy().replace(['/', '.'], "_");
        tree_shape(&platform, &name, &String::from_utf8_lossy(&source));
    }
}

/// `nya format` of `source` at `/project/main.nl` on a fresh simulated platform: the exit code and the file after.
fn format_once(source: &[u8]) -> (u8, Vec<u8>) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let path = Path::new("/project/main.nl");
    platform.files.write(path, source).expect("the simulated file system writes");
    let code = cli::run(&["format", "/project/main.nl"].map(str::to_owned), &platform);
    (code, platform.files.read(path).expect("the file reads"))
}

/// The significant tokens of `source`, which fix its tree: each kind with its text, a number's text in lowercase,
/// since the formatter respells the case of its digits, and without a comma before a closing bracket, which the
/// formatter adds to a list it breaks, R-004.
fn tree_tokens(source: &[u8]) -> Vec<(TokenKind, String)> {
    let tokens: Vec<(TokenKind, String)> = lex(source)
        .items(source)
        .filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof)
        .map(|item| {
            let text = String::from_utf8_lossy(item.text);
            let text = if item.kind == TokenKind::Number { text.to_ascii_lowercase() } else { text.into_owned() };
            (item.kind, text)
        })
        .collect();
    let closing = [TokenKind::ParenClose, TokenKind::BracketClose, TokenKind::BraceClose];
    let mut kept = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1).map(|(kind, _)| *kind);
        if token.0 == TokenKind::Comma && next.is_some_and(|kind| closing.contains(&kind)) {
            continue;
        }
        kept.push(token.clone());
    }
    kept
}

#[test]
fn r004_generated_programs_format_idempotently_over_10k_seeds() {
    let test = SeededTest {
        target: "properties",
        name: "r004_generated_programs_format_idempotently_over_10k_seeds",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed| {
        let source = first_light_case(seed).source;
        let (code, once) = format_once(&source);
        if code != 0 {
            return Err(format!("nya format exits {code} on the generated program"));
        }
        let (code, twice) = format_once(&once);
        if code != 0 || twice != once {
            return Err(format!("formatting the formatted program exits {code} or changes it"));
        }
        if tree_tokens(&once) != tree_tokens(&source) {
            return Err("formatting changes the program's tree".to_owned());
        }
        Ok(())
    });
}

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const SOURCE_PATH: &str = "/project/main.nl";
/// The most elements either array of a generated pair holds.
const ELEMENT_COUNT_MAX: u64 = 4;
/// Generated elements stay below this, so the bumped one never overflows.
const ELEMENT_BOUND: u64 = 1 << 31;

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
fn platform_with_std(seed: Seed) -> Platform {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// `count` elements below `ELEMENT_BOUND`, written as a list's items.
fn elements_draw(random: &mut Random) -> String {
    let count = 1 + random.below(ELEMENT_COUNT_MAX);
    (0..count).map(|_| random.below(ELEMENT_BOUND).to_string()).collect::<Vec<_>>().join(", ")
}

/// A program whose `FIRST` and `SECOND` hold one value graph built in two allocation orders, `CHANGED` the graph with
/// one element bumped, and the zeros and NaNs of either sign.
fn encoding_source(random: &mut Random) -> Vec<u8> {
    let (left, right) = (elements_draw(random), elements_draw(random));
    let (left_count, right_count) = (left.split(", ").count(), right.split(", ").count());
    format!(
        "scope main;

const meta := scope \"std/meta\";

const Pair := struct {{
    left: Slice(*u32);
    right: Slice(*u32);
}};

const pair_make := fn(left_first: b8, bump: u32) -> Pair {{
    let mut left: u32[{left_count}] = .{{ {left} }};
    let right: u32[{right_count}] = .{{ {right} }};
    left[0] = left[0] + bump;
    if left_first {{
        let left_copy := meta.arena().copy(left[..]);
        return .{{ left = left_copy, right = meta.arena().copy(right[..]) }};
    }}
    let right_copy := meta.arena().copy(right[..]);
    return .{{ left = meta.arena().copy(left[..]), right = right_copy }};
}};

const FIRST: Pair = pair_make(true, 0);
const SECOND: Pair = pair_make(false, 0);
const CHANGED: Pair = pair_make(true, 1);

const ZERO: f32 = 0.0;
const NEGATIVE_ZERO: f32 = -ZERO;
const NAN: f32 = ZERO / ZERO;
const NEGATIVE_NAN: f32 = -NAN;
"
    )
    .into_bytes()
}

/// `nya check -compiler_dump constant -format json` over `source`: each constant's stable name to its canonical
/// encoding, from one `dump` event per constant.
fn encodings_dumped(platform: &Platform, source: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let arguments = ["check", SOURCE_PATH, "-compiler_dump", "constant", "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    if code != 0 {
        return Err(format!("nya check exits {code}: {output}"));
    }
    let events = output.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok());
    Ok(events
        .filter(|event| event["event"] == "dump" && event["stage"] == "constant")
        .filter_map(|event| Some((event["name"].as_str()?.to_owned(), event["encoding"].as_str()?.to_owned())))
        .collect())
}

/// The encodings of `left` and `right` are equal exactly when `equal` says.
fn encodings_compare(encodings: &BTreeMap<String, String>, left: &str, right: &str, equal: bool) -> Result<(), String> {
    let encoding = |name: &str| {
        encodings
            .get(&format!("main.{name}"))
            .ok_or_else(|| format!("no `constant` dump for main.{name}: {encodings:?}"))
    };
    let (left_encoding, right_encoding) = (encoding(left)?, encoding(right)?);
    if (left_encoding == right_encoding) == equal {
        Ok(())
    } else {
        let relation = if equal { "equal" } else { "different" };
        Err(format!("{left} {left_encoding} and {right} {right_encoding} should encode {relation}"))
    }
}

/// Two equal value graphs whose allocations were made in different orders encode equally, a changed element does not,
/// `-0.0` and `0.0` encode differently and the NaNs of either sign as one.
#[test]
fn r289_relabelled_value_graphs_encode_equally() {
    let test =
        SeededTest { target: "properties", name: "r289_relabelled_value_graphs_encode_equally", seeds_full: 1_000 };
    let platform = platform_with_std(Seed(0));
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let source = encoding_source(&mut random);
        let encodings = encodings_dumped(&platform, &source)?;
        encodings_compare(&encodings, "FIRST", "SECOND", true)?;
        encodings_compare(&encodings, "FIRST", "CHANGED", false)?;
        encodings_compare(&encodings, "ZERO", "NEGATIVE_ZERO", false)?;
        encodings_compare(&encodings, "NAN", "NEGATIVE_NAN", true)
    });
}

/// `bits_of` called on `0.0` and `-0.0`, which are two memo keys, and on two NaNs, which are one; each result beside a
/// constant holding the bits it must have.
const MEMO_SOURCE: &[u8] = b"scope main;

const convert := scope \"std/convert\";

const bits_of := fn(value: f32) -> u32 {
    return convert.bits(value);
};

const ZERO: f32 = 0.0;
const NEGATIVE_ZERO: f32 = -ZERO;
const NAN: f32 = ZERO / ZERO;
const NEGATIVE_NAN: f32 = -NAN;

const ZERO_BITS: u32 = bits_of(ZERO);
const NEGATIVE_ZERO_BITS: u32 = bits_of(NEGATIVE_ZERO);
const NAN_BITS: u32 = bits_of(NAN);
const NEGATIVE_NAN_BITS: u32 = bits_of(NEGATIVE_NAN);

const ZERO_EXPECTED: u32 = 0x0;
const NEGATIVE_ZERO_EXPECTED: u32 = 0x80000000;
const NAN_EXPECTED: u32 = 0x7fc00000;
";

/// Memo keys are the canonical encoding: a key by float equality would hand `-0.0` the result of `0.0`, and one by raw
/// bits would keep two NaNs apart.
#[test]
fn r289_memo_keys_tell_negative_zero_from_zero() {
    let encodings =
        encodings_dumped(&platform_with_std(Seed(0)), MEMO_SOURCE).unwrap_or_else(|message| panic!("{message}"));
    let cases = [
        ("ZERO_BITS", "ZERO_EXPECTED", true),
        ("NEGATIVE_ZERO_BITS", "NEGATIVE_ZERO_EXPECTED", true),
        ("ZERO_BITS", "NEGATIVE_ZERO_BITS", false),
        ("NAN_BITS", "NAN_EXPECTED", true),
        ("NEGATIVE_NAN_BITS", "NAN_EXPECTED", true),
    ];
    for (left, right, equal) in cases {
        if let Err(message) = encodings_compare(&encodings, left, right, equal) {
            panic!("{message}");
        }
    }
}

/// The highlight query `tree-sitter.json` names, R-402, which `tree-sitter test` runs `test/highlight/` against.
const HIGHLIGHT_QUERY: &str = "editors/nvim/queries/nya/highlights.scm";

/// Every file under `directory`, sorted, leaving out a project's generated `out/`. An entry is a file when listing it
/// says it is not a directory; any other failure to list it is the test's.
fn files_under(files: &dyn FileSystem, directory: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    for path in files.read_dir(directory)? {
        if path.file_name().is_some_and(|name| name == "out") {
            continue;
        }
        match files_under(files, &path, found) {
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => found.push(path),
            result => result?,
        }
    }
    Ok(())
}

/// Copies the grammar's sources, corpus and highlight query from `root` into `mirror`, keeping their relative paths,
/// and removes a corpus file the checkout no longer has, so `tree-sitter generate` never writes into the checkout and
/// never makes `crates/fuzz`'s generated parser stale.
fn grammar_mirror(files: &dyn FileSystem, root: &Path, mirror: &Path) -> io::Result<()> {
    let grammar = Path::new(GRAMMAR_DIRECTORY);
    let mut sources = vec![root.join(grammar).join("grammar.js"), root.join(grammar).join("tree-sitter.json")];
    sources.push(root.join(HIGHLIGHT_QUERY));
    files_under(files, &root.join(grammar).join("test"), &mut sources)?;
    for source in &sources {
        let relative = source.strip_prefix(root).map_err(io::Error::other)?;
        let bytes = files.read(source)?;
        let copy = mirror.join(relative);
        if files.read(&copy).ok().as_deref() != Some(bytes.as_slice()) {
            files.write(&copy, &bytes)?;
        }
    }
    let mirrored_tests = mirror.join(grammar).join("test");
    let mut copies = Vec::new();
    if files.exists(&mirrored_tests) {
        files_under(files, &mirrored_tests, &mut copies)?;
    }
    for copy in copies {
        let relative = copy.strip_prefix(mirror).map_err(io::Error::other)?;
        if !sources.contains(&root.join(relative)) {
            files.remove_file(&copy)?;
        }
    }
    Ok(())
}

/// The `tree-sitter` CLI version `benches/budgets.toml [tools]` pins, COMPILER_SPEC, Dependencies.
fn tree_sitter_version_pinned(platform: &Platform) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/budgets.toml");
    let text = platform.files.read(&path).expect("benches/budgets.toml reads");
    let budgets: toml::Table = toml::from_str(&String::from_utf8_lossy(&text)).expect("benches/budgets.toml parses");
    let pinned = budgets.get("tools").and_then(|tools| tools.get("tree_sitter")).and_then(toml::Value::as_str);
    pinned.expect("benches/budgets.toml pins tree_sitter under [tools]").to_owned()
}

/// R-007's grammar, generated by the pinned CLI in a copy under the test's target directory, passes its corpus and
/// highlight assertions; that it parses every source file is the gate test
/// `r007_grammar_parses_every_std_and_example_file`.
#[test]
fn grammar_passes_its_corpus_and_highlight_assertions() {
    let platform = Platform::real();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mirror = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tree-sitter-grammar");
    let grammar = mirror.join(GRAMMAR_DIRECTORY);
    let libraries = mirror.join("libraries");
    let pinned = tree_sitter_version_pinned(&platform);
    let printed = tree_sitter_run_in(&platform, root, &libraries, &["--version".to_owned()])
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(printed.split_whitespace().nth(1), Some(pinned.as_str()), "tree-sitter on PATH is not the pinned one");
    grammar_mirror(platform.files.as_ref(), root, &mirror)
        .unwrap_or_else(|error| panic!("the grammar does not copy to {}: {error}", mirror.display()));
    let generate = tree_sitter_run_in(&platform, &grammar, &libraries, &["generate".to_owned()]);
    generate.unwrap_or_else(|error| panic!("tree-sitter generate failed: {error}"));
    let test = tree_sitter_run_in(&platform, &grammar, &libraries, &["test".to_owned()]);
    test.unwrap_or_else(|error| panic!("the corpus of test/corpus/ or test/highlight/ fails: {error}"));
}

/// Lines moved below the scope line, which shift every declaration and change none.
const INSERTED_LINES: &[&str] = &["\n", "// moved\n", "\n\n// moved\n\n", "\t\n"];

#[test]
fn outline_agrees_with_the_tree() {
    let test = SeededTest { target: "properties", name: "outline_agrees_with_the_tree", seeds_full: 2_000 };
    seeded_run(&test, |seed: Seed| {
        fuzz::targets::outline(&program_generate(seed, &GenerateOptions::STANDARD).source);
        Ok(())
    });
}

#[test]
fn load_declarations_position_free() {
    let test = SeededTest { target: "properties", name: "load_declarations_position_free", seeds_full: 2_000 };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let program = program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD);
        let input = String::from_utf8(program.source.clone()).map_err(|_| "a program is UTF-8".to_owned())?;
        let name = program.scope_name_text().ok_or_else(|| "a program names its scope".to_owned())?;
        let path = PathBuf::from(format!("/project/{name}.nl"));
        let scope_line = format!("scope {name};\n");
        let inserted = INSERTED_LINES[random.below(INSERTED_LINES.len() as u64) as usize];
        if !input.contains(&scope_line) {
            return Err(format!("{input:?} holds no line {scope_line:?}"));
        }
        let moved = input.replacen(&scope_line, &format!("{scope_line}{inserted}"), 1);
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let mut database = Database::new(layout, 1, spirv_compile);
        let added =
            database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(input.as_bytes().to_vec())]).added;
        let copies = |database: &Database| {
            let summary = database.file_summary(added[0]);
            summary.declarations.iter().map(|&declaration| database.declaration_syntax(declaration)).collect::<Vec<_>>()
        };
        let before = copies(&database);
        let edit = database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(moved.as_bytes().to_vec())]);
        if !edit.changed.is_empty() {
            return Err(format!("moving {input:?} down by {inserted:?} changed {} declarations", edit.changed.len()));
        }
        if copies(&database) != before {
            return Err(format!("the copies of {input:?} moved with their file"));
        }
        Ok(())
    });
}

/// The files of a generated program of constants, in path order.
const CYCLE_FILES: usize = 3;
const CYCLE_CONSTANTS_MAX: u64 = 12;

/// Constants of several files, each a number or another's name, aliases and typed ones mixed, or as many types, each
/// empty, an alias or a struct holding another by value: every cycle among them is
/// one error, at its member with the smallest key and naming each member's use, every other constant checks clean, and
/// an edit of one file leaves the database as a fresh one of the same texts, R-198, R-380, R-381.
#[test]
fn check_reports_each_cycle_of_constants_once() {
    let test =
        SeededTest { target: "properties", name: "check_reports_each_cycle_of_constants_once", seeds_full: 1_000 };
    let paths: Vec<PathBuf> = (0..CYCLE_FILES).map(|file| PathBuf::from(format!("/project/f{file}.nl"))).collect();
    let texts_write = |uses: &[Option<usize>], typed: &[bool], types: bool| -> Vec<String> {
        let mut texts: Vec<String> = (0..CYCLE_FILES)
            .map(|file| {
                let imports = (0..CYCLE_FILES).map(|other| format!("const f{other} := scope \"f{other}\";\n"));
                format!("scope f{file};\n{}", imports.collect::<String>())
            })
            .collect();
        for (constant, used) in uses.iter().enumerate() {
            let file = constant % CYCLE_FILES;
            let value = match used {
                None if types => "struct { }".to_owned(),
                None => "7".to_owned(),
                Some(used) if used % CYCLE_FILES == file => format!("C{used:02}"),
                Some(used) => format!("f{}.C{used:02}", used % CYCLE_FILES),
            };
            let declared = match (typed[constant], types, used) {
                (true, true, Some(_)) => format!(" := struct {{ held: {value}; }}"),
                (true, false, _) => format!(": u8 = {value}"),
                _ => format!(" := {value}"),
            };
            texts[file].push_str(&format!("pub const C{constant:02}{declared};\n"));
        }
        texts
    };
    let reports = |database: &Database| -> Vec<(PathBuf, Vec<Diagnostic>)> {
        let files = database.files().iter();
        files.map(|&file| (database.path(file).to_path_buf(), database.file_check_diagnostics(file))).collect()
    };
    let database_new = || {
        Database::new(
            Layout {
                library: Library::of_scopes("/toolchain", &["engine", "std"]),
                project: PathBuf::from("/project"),
            },
            1,
            spirv_compile,
        )
    };
    let sources = |texts: &[String]| texts.iter().map(|text| SourceText::read(text.clone().into_bytes())).collect();
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let count = 1 + random.below(CYCLE_CONSTANTS_MAX) as usize;
        let mut uses: Vec<Option<usize>> =
            (0..count).map(|_| (random.below(5) > 0).then(|| random.below(count as u64) as usize)).collect();
        let typed: Vec<bool> = (0..count).map(|_| random.below(2) == 0).collect();
        let types = random.below(2) == 0;
        let mut database = database_new();
        database.precedence_hold();
        for round in 0..2 {
            let texts = texts_write(&uses, &typed, types);
            database.apply_edit(&paths, sources(&texts));
            // Each constant names one other at most, so walking on from it as often as there are constants ends on a
            // cycle or at a number.
            let on_cycle = |constant: usize| {
                let mut at = constant;
                let mut length = 0;
                while let Some(next) = uses[at] {
                    (at, length) = (next, length + 1);
                    if at == constant {
                        return Some(length);
                    }
                    if length > count {
                        break;
                    }
                }
                None
            };
            let mut wanted: Vec<(PathBuf, String, usize)> = Vec::new();
            for constant in 0..count {
                let Some(length) = on_cycle(constant) else { continue };
                let mut members = vec![constant];
                while members.len() < length {
                    members.extend(uses[members[members.len() - 1]]);
                }
                if members.iter().all(|&member| (constant % CYCLE_FILES, constant) <= (member % CYCLE_FILES, member)) {
                    wanted.push((
                        paths[constant % CYCLE_FILES].clone(),
                        format!("`C{constant:02}` needs itself"),
                        length,
                    ));
                }
            }
            wanted.sort();
            let reported = reports(&database);
            let mut found: Vec<(PathBuf, String, usize)> = Vec::new();
            for (path, diagnostics) in &reported {
                for diagnostic in diagnostics {
                    let message: String = diagnostic.message.chars().take("`C00` needs itself".len()).collect();
                    found.push((path.clone(), message, diagnostic.labels.len()));
                }
            }
            found.sort();
            if found != wanted {
                return Err(format!("round {round}: {found:?} for the cycles {wanted:?} of {texts:#?}"));
            }
            let mut fresh = database_new();
            fresh.apply_edit(&paths, sources(&texts));
            if reports(&fresh) != reported {
                return Err(format!("the edited database differs from a fresh one of {texts:#?}"));
            }
            let edited = random.below(count as u64) as usize;
            uses[edited] = (random.below(3) > 0).then(|| random.below(count as u64) as usize);
        }
        Ok(())
    });
}

/// Structs that hold up to three others each: each error is a real cycle that starts at its smallest member, without the
/// members errors start at no cycle is left, and an edit leaves the database as a fresh one of the same text, R-198.
#[test]
fn check_reports_the_cycles_that_share_types() {
    let test =
        SeededTest { target: "properties", name: "check_reports_the_cycles_that_share_types", seeds_full: 1_000 };
    let path = [PathBuf::from("/project/main.nl")];
    let text_write = |held: &[Vec<usize>]| {
        let mut text = "scope main;\n".to_owned();
        for (index, others) in held.iter().enumerate() {
            let fields = others.iter().enumerate().map(|(field, other)| format!(" f{field}: T{other};"));
            text.push_str(&format!("const T{index} := struct {{{} }};\n", fields.collect::<String>()));
        }
        text
    };
    let database_of = |text: &str| {
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let mut database = Database::new(layout, 1, spirv_compile);
        database.apply_edit(&path, vec![SourceText::read(text.as_bytes().to_vec())]);
        database
    };
    let reports = |database: &Database| -> Vec<Diagnostic> {
        database.files().iter().flat_map(|&file| database.file_check_diagnostics(file)).collect()
    };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        // One digit names each, so the names sort as the indices do.
        let count = 1 + random.below(8) as usize;
        let mut others = || -> Vec<usize> {
            let fields = random.below(4);
            (0..fields).map(|_| random.below(count as u64) as usize).collect()
        };
        let mut held: Vec<Vec<usize>> = (0..count).map(|_| others()).collect();
        let mut database = database_of(&text_write(&held));
        database.precedence_hold();
        for _ in 0..2 {
            let text = text_write(&held);
            database.apply_edit(&path, vec![SourceText::read(text.clone().into_bytes())]);
            let reported = reports(&database);
            let mut starts = vec![false; count];
            for diagnostic in &reported {
                let steps: Vec<(usize, usize)> = (0..count)
                    .flat_map(|from| (0..count).map(move |to| (from, to)))
                    .filter(|(from, to)| diagnostic.message.contains(&format!("`T{from}` needs `T{to}`")))
                    .collect();
                let start = steps.iter().map(|&(from, _)| from).min();
                let is_real =
                    steps.len() == diagnostic.labels.len() && steps.iter().all(|(from, to)| held[*from].contains(to));
                let starts_smallest =
                    start.is_some_and(|start| diagnostic.message.starts_with(&format!("`T{start}` ")));
                if !is_real || !starts_smallest {
                    return Err(format!("{:?} is no cycle of {text}", diagnostic.message));
                }
                starts
                    .iter_mut()
                    .zip(0..)
                    .filter(|(_, index)| Some(*index) == start)
                    .for_each(|(is_start, _)| *is_start = true);
            }
            // A type is laid out once all it holds is; what never is lies on or before a cycle without a start.
            let mut laid_out = starts;
            for _ in 0..count {
                for index in 0..count {
                    laid_out[index] = laid_out[index] || held[index].iter().all(|&other| laid_out[other]);
                }
            }
            if laid_out.contains(&false) {
                return Err(format!("a cycle has no error: {reported:?} for {text}"));
            }
            if reports(&database_of(&text)) != reported {
                return Err(format!("the edited database differs from a fresh one of {text}"));
            }
            held[0] = others();
        }
        Ok(())
    });
}

/// The files of the checkout's `lib/` that a program without imports reaches, as `LIBRARY_PATH` holds them, and their
/// texts.
fn std_texts() -> (Vec<PathBuf>, Vec<SourceText>) {
    let reached = std_reached(&[]);
    reached.iter().map(|(path, text)| (Path::new(LIBRARY_PATH).join(path), SourceText::read(text.to_vec()))).unzip()
}

/// Whether a value lies in a scalar's range, from the bit width alone.
fn in_range(scalar: Scalar, negative: bool, magnitude: u128) -> bool {
    let bits = scalar.bits();
    match (scalar.is_signed(), negative) {
        (false, true) => magnitude == 0,
        (false, false) => bits == 128 || magnitude < 1u128 << bits,
        (true, true) => magnitude <= 1u128 << (bits - 1),
        (true, false) => magnitude < 1u128 << (bits - 1),
    }
}

/// A field at any depth under a local, a parameter or a pointer is written, and pointed to by `&mut`, exactly when `mut`
/// marks what it is reached through last, R-047, R-113: a write a `mut` allows checks clean, any other is one `N0034`.
#[test]
fn check_places_are_written_through_mut_alone() {
    const DEPTH_MAX: u64 = 5;
    let test = SeededTest::new("properties", "check_places_are_written_through_mut_alone", 500);
    let (std_paths, std_texts) = std_texts();
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let depth = 1 + random.below(DEPTH_MAX);
        let mut writable = false;
        let mut types = "const Level0 := struct {\n    value: u32;\n};\n".to_owned();
        let mut path = ".value".to_owned();
        let mut decided = false;
        // The innermost pointer a path crosses alone decides, so the levels are drawn from the innermost out.
        for level in 1..=depth {
            let form = ["", "*", "*mut "][random.below(3) as usize];
            types.push_str(&format!(
                "const Level{level} := struct {{\n    before: u8;\n    next: {form}Level{};\n}};\n",
                level - 1
            ));
            path.insert_str(0, ".next");
            if !form.is_empty() && !decided {
                writable = form == "*mut ";
                decided = true;
            }
        }
        let root = ["value: ", "value: *", "value: *mut "][random.below(3) as usize];
        if !decided {
            writable = root == "value: *mut ";
        }
        let local = random.below(2) == 1;
        let (binding, name) = if local { ("    let mut held := value;\n", "held") } else { ("", "value") };
        if !decided && root == "value: " {
            writable = local;
        }
        let write = if random.below(2) == 1 {
            format!("{name}{path} = 1;")
        } else {
            format!("let writer := &mut {name}{path};")
        };
        let source =
            format!("scope main;\n\n{types}\nconst f := fn({root}Level{depth}) {{\n{binding}    {write}\n}};\n");
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let mut database = Database::new(layout, 1, spirv_compile);
        let mut paths = std_paths.clone();
        let mut texts = std_texts.clone();
        paths.push(PathBuf::from("/project/main.nl"));
        texts.push(SourceText::read(source.clone().into_bytes()));
        database.apply_edit(&paths, texts);
        let main = database.file(std::path::Path::new("/project/main.nl")).ok_or("main is held")?;
        let codes: Vec<Code> = database.file_check_diagnostics(main).iter().map(|diagnostic| diagnostic.code).collect();
        let expected: &[Code] = if writable { &[] } else { &[Code::PlaceInvalid] };
        if codes != expected {
            return Err(format!("{source:?} gives {codes:?}, {expected:?} expected"));
        }
        Ok(())
    });
}

/// A number literal in one of R-262's forms and its value: an integer in each base, a decimal float and a hexadecimal
/// one, their exponents reaching past both float types' ends.
fn number_random(random: &mut Random) -> (String, BigRational) {
    let digits = |random: &mut Random, radix: u32, count: u64| -> String {
        let digit = |random: &mut Random| char::from_digit(random.below(u64::from(radix)) as u32, radix).unwrap_or('0');
        (0..count).map(|_| digit(random)).collect()
    };
    let number = |digits: &str, radix: u32| BigInt::parse_bytes(digits.as_bytes(), radix).expect("digits of the radix");
    let exponent_max = [12, 170, 1100][random.below(3) as usize];
    let exponent = random.below(2 * exponent_max + 1) as i32 - exponent_max as i32;
    let power = |base: i32, exponent: i32| BigRational::from_integer(base.into()).pow(exponent);
    match random.below(3) {
        0 => {
            let (prefix, radix, digits_max) =
                [("", 10, 45), ("0x", 16, 36), ("0o", 8, 48), ("0b", 2, 140)][random.below(4) as usize];
            let count = random.below(digits_max) + 1;
            let digits = digits(random, radix, count);
            let value = number(&digits, radix);
            let written = if radix == 10 { value.to_string() } else { digits };
            (format!("{prefix}{written}"), BigRational::from_integer(value))
        }
        form => {
            let radix = if form == 1 { 10 } else { 16 };
            let (count, fraction_count) = (random.below(20) + 1, random.below(20) + 1);
            let whole = number(&digits(random, radix, count), radix).to_str_radix(radix);
            let fraction = digits(random, radix, fraction_count);
            let value = BigRational::from_integer(number(&format!("{whole}{fraction}"), radix))
                * power(radix as i32, -(fraction_count as i32));
            if form == 1 {
                let exponent = exponent / 3;
                (format!("{whole}.{fraction}e{exponent}"), value * power(10, exponent))
            } else {
                (format!("0x{whole}.{fraction}p{exponent}"), value * power(2, exponent))
            }
        }
    }
}

/// `number`'s value in an integer type against its rational `value`: itself, the integers around it or out of range.
fn exact_integer_judge(number: &Number, scalar: Scalar, value: &BigRational) -> bool {
    let (minimum, maximum) = scalar.range();
    let rational = |integer: Integer| {
        BigRational::from_integer(integer.to_string().parse::<BigInt>().expect("an integer in decimal"))
    };
    let within = *value >= rational(minimum) && *value <= rational(maximum);
    match number.integer(scalar) {
        Ok(integer) => within && rational(integer) == *value,
        Err(NumberFault::Inexact { below, above }) => {
            let around = (value.floor().to_integer().to_string(), value.ceil().to_integer().to_string());
            within && !value.is_integer() && (below, above) == around
        }
        Err(NumberFault::OutOfRange { .. }) => !within,
        Err(_) => false,
    }
}

/// `number`'s value in a float type against its rational `value`: no neighbour of the result is nearer, the even one
/// winning a tie, and a form that must be exact is.
fn exact_float_judge(number: &Number, scalar: Scalar, value: &BigRational) -> bool {
    let rational = |float: f64| BigRational::from_float(float).expect("a finite float");
    let is_narrow = scalar == Scalar::F32;
    // A float of the type as the `f64` that holds it, its neighbours, and whether its significand is even.
    let read = |bits: u64| if is_narrow { f64::from(f32::from_bits(bits as u32)) } else { f64::from_bits(bits) };
    let largest = if is_narrow { f64::from(f32::MAX) } else { f64::MAX };
    let last_step =
        &rational(largest) - &rational(if is_narrow { f64::from(f32::MAX.next_down()) } else { largest.next_down() });
    let magnitude = if *value < rational(0.0) { -value.clone() } else { value.clone() };
    let rounds = number.form == Form::DecimalFloat;
    match number.float(scalar) {
        Ok(bits) => {
            let found = rational(read(bits));
            let distance = |other: &BigRational| if other > value { other - value } else { value - other };
            let sign = 1u64 << (scalar.bits() - 1);
            let nearest = [bits.wrapping_sub(1), bits + 1].into_iter().all(|neighbour| {
                if bits & !sign == 0 && neighbour < bits || !read(neighbour).is_finite() {
                    return true;
                }
                let (near, far) = (distance(&found), distance(&rational(read(neighbour))));
                near < far || near == far && bits & 1 == 0
            });
            if rounds { nearest } else { found == *value }
        }
        Err(NumberFault::Inexact { below, above }) => {
            let bits = |text: &str| {
                if is_narrow {
                    text.parse::<f32>().map_or(0, |float| u64::from(float.to_bits()))
                } else {
                    text.parse::<f64>().map_or(0, f64::to_bits)
                }
            };
            let (below, above) = (bits(&below), bits(&above));
            let between = rational(read(below)) < *value && rational(read(above)) > *value;
            !rounds && between && below.abs_diff(above) == 1
        }
        Err(NumberFault::OutOfRange { .. }) => {
            let half_past = rational(largest) + last_step / BigInt::from(2);
            if rounds { magnitude >= half_past } else { magnitude > rational(largest) }
        }
        Err(_) => false,
    }
}

/// A literal of any form and either sign gives each number type what exact rational arithmetic gives, R-262: the one
/// value, the values around it, or the range it lies outside.
#[test]
fn exact_literals_equal_the_rational_oracle() {
    let test = SeededTest::new("properties", "exact_literals_equal_the_rational_oracle", 2000);
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let (text, magnitude) = number_random(&mut random);
        let negative = random.below(2) == 1;
        let value = if negative { -magnitude } else { magnitude };
        let number = Number::parse(text.as_bytes(), negative).map_err(|fault| format!("{text}: {fault:?}"))?;
        for &scalar in Scalar::ALL.iter().filter(|scalar| **scalar != Scalar::B8) {
            let holds = if scalar.is_float() {
                exact_float_judge(&number, scalar, &value)
            } else {
                exact_integer_judge(&number, scalar, &value)
            };
            if !holds {
                let given = (number.integer(scalar), number.float(scalar));
                return Err(format!("{text}, negative {negative}, into {scalar} gives {given:?}"));
            }
        }
        Ok(())
    });
}

/// R-262: a decimal float's magnitude holds both bounds, 2 to minus and plus 100,000, written with every digit, and
/// nothing past them, however far down the digit that passes stands.
#[test]
fn exact_float_bounds_are_decided_by_the_last_digit() {
    let smallest = BigInt::from(5).pow(100_000).to_string();
    let below = BigInt::from(5).pow(100_000) - 1;
    let largest = BigInt::from(2).pow(100_000).to_string();
    let zeros = "0".repeat(100_000);
    let holds = |text: String| Number::parse(text.as_bytes(), false).is_ok();
    assert!(holds(format!("{smallest}e-100000")));
    assert!(holds(format!("{smallest}.{zeros}1e-100000")));
    assert!(!holds(format!("{below}e-100000")));
    assert!(!holds(format!("{below}.{}e-100000", "9".repeat(100_000))));
    assert!(holds(format!("{largest}.{zeros}")));
    assert!(!holds(format!("{largest}.{zeros}1")));
}

/// An integer literal returned as an integer scalar checks clean exactly when it lies in the scalar's range, and is
/// one error otherwise, R-261, R-310.
#[test]
fn check_literals_take_their_type_or_one_error() {
    let test = SeededTest::new("properties", "check_literals_take_their_type_or_one_error", 500);
    let (std_paths, std_texts) = std_texts();
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let scalar = Scalar::INTEGERS[random.below(Scalar::INTEGERS.len() as u64) as usize];
        let shift = random.below(129) as u32;
        let magnitude = 1u128.checked_shl(shift).unwrap_or(0).wrapping_add(random.below(5) as u128).wrapping_sub(2);
        let negative = random.below(2) == 1 && magnitude != 0;
        let value = if negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) };
        let source = format!("scope main;\n\nconst f := fn() -> {scalar} {{\n    return {value};\n}};\n");
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let mut database = Database::new(layout, 1, spirv_compile);
        let mut paths = std_paths.clone();
        let mut texts = std_texts.clone();
        paths.push(PathBuf::from("/project/main.nl"));
        texts.push(SourceText::read(source.clone().into_bytes()));
        database.apply_edit(&paths, texts);
        let main = database.file(std::path::Path::new("/project/main.nl")).ok_or("main is held")?;
        let diagnostics = database.file_check_diagnostics(main);
        let expected = usize::from(!in_range(scalar, negative, magnitude));
        if diagnostics.len() != expected {
            return Err(format!("{source:?} gives {diagnostics:?}, {expected} expected"));
        }
        Ok(())
    });
}

/// The infix operators `language/core` declares.
const INFIXES: &[&str] = &["*", "/", "%", "+", "-", "<", "<=", ">", ">=", "==", "!=", "&", "^", "|"];
const CHAIN_OPERANDS_MAX: u64 = 12;
/// The fewest of the seeds whose chain folds to a tree; the others' operators do not chain or are unrelated.
const CHAINS_FOLDED_MIN: u64 = 60;

/// The first chain of `value`'s body, folded by the checkout's `language/core`, as its fully parenthesized text; `None`
/// when it gives its one diagnostic instead.
fn chain_folded(std: &(Vec<PathBuf>, Vec<SourceText>), chain: &str) -> Result<Option<String>, String> {
    let source = format!("scope main;\n\nconst value := fn() {{\n    let value := {chain};\n}};\n");
    let main = PathBuf::from("/project/main.nl");
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, spirv_compile);
    let paths = [std.0.as_slice(), std::slice::from_ref(&main)].concat();
    let texts = [std.1.as_slice(), &[SourceText::read(source.into_bytes())]].concat();
    database.apply_edit(&paths, texts);
    let file = database.file(&main).ok_or("main is held")?;
    let declaration = database.file_summary(file).declarations[0];
    let syntax = database.declaration_syntax(declaration).ok_or("the declaration has its copy")?;
    let folded = database.expression_fold(declaration);
    let outermost = folded.chains.iter().max_by_key(|folded| {
        let range = syntax.tree.byte_range(folded.chain);
        range.end - range.start
    });
    let root = outermost.ok_or_else(|| format!("`{chain}` holds no chain"))?.root;
    match (root, database.file_fold_diagnostics(file).len()) {
        (Some(root), 0) => Ok(Some(folded.text(&syntax, root))),
        (None, 1) => Ok(None),
        (root, count) => Err(format!("`{chain}` gives {root:?} and {count} diagnostics")),
    }
}

/// A chain over `language/core`'s operators folds to a tree holding its operands and operators in their written order,
/// or is one error, and the tree written with its parentheses folds to the same tree, R-269.
#[test]
fn fold_keeps_operands_in_order_and_refolds_to_itself() {
    let test = SeededTest::new("properties", "fold_keeps_operands_in_order_and_refolds_to_itself", 300);
    let std = std_texts();
    let (ran, trees) = (Cell::new(0u64), Cell::new(0u64));
    seeded_run(&test, |seed: Seed| {
        ran.set(ran.get() + 1);
        let mut random = Random::from_seed(seed);
        let mut chain = "a0".to_owned();
        for index in 1..=1 + random.below(CHAIN_OPERANDS_MAX) {
            let infix = INFIXES[random.below(INFIXES.len() as u64) as usize];
            let prefix = if random.below(4) == 0 { "*" } else { "" };
            chain.push_str(&format!(" {infix} {prefix}a{index}"));
        }
        let Some(tree) = chain_folded(&std, &chain)? else { return Ok(()) };
        trees.set(trees.get() + 1);
        if tree.replace(['(', ')'], "") != chain {
            return Err(format!("`{chain}` folds to `{tree}`, which reorders it"));
        }
        // The text around a whole chain is one pair more than the chain itself.
        let inner = tree.strip_prefix('(').and_then(|tree| tree.strip_suffix(')')).ok_or("a tree has parentheses")?;
        let again = chain_folded(&std, inner)?.ok_or_else(|| format!("`{inner}` does not fold"))?;
        if again != tree {
            return Err(format!("`{chain}` folds to `{tree}`, and that to `{again}`"));
        }
        Ok(())
    });
    // A replay of one seed runs that one alone.
    if ran.get() >= test.seeds_full {
        assert!(trees.get() >= CHAINS_FOLDED_MIN, "{} of {} chains fold to a tree", trees.get(), ran.get());
    }
}

/// A database over the checkout's `std/` and `source` as `SOURCE_PATH`.
fn database_with(source: &str) -> Database {
    database_of(&[(PathBuf::from(SOURCE_PATH), source.to_owned())])
}

/// The files of a program, each with its path.
fn database_of(files: &[(PathBuf, String)]) -> Database {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, spirv_compile);
    let (mut paths, mut texts) = std_texts();
    for (path, source) in files {
        paths.push(path.clone());
        texts.push(SourceText::read(source.as_bytes().to_vec()));
    }
    database.apply_edit(&paths, texts);
    database
}

/// `left + right` over two integer types is the wider one's where one widens into the other, R-031, and one error
/// where neither does.
#[test]
fn operands_join_into_the_type_the_other_widens_to() {
    let test = SeededTest::new("properties", "operands_join_into_the_type_the_other_widens_to", 300);
    let mut database = database_with("scope main;\n");
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut draw = || Scalar::INTEGERS[random.below(Scalar::INTEGERS.len() as u64) as usize];
        let (left, right) = (draw(), draw());
        let joined = if integer_widens(left, right) {
            Some(right)
        } else if integer_widens(right, left) {
            Some(left)
        } else {
            None
        };
        let result = joined.unwrap_or(left);
        let source = format!(
            "scope main;\n\nconst f := fn(left: {left}, right: {right}) -> {result} {{\n    return left + right;\n}};\n"
        );
        let path = PathBuf::from(SOURCE_PATH);
        database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(source.clone().into_bytes())]);
        let diagnostics = database.file_check_diagnostics(database.file(&path).ok_or("the source is held")?);
        if diagnostics.len() != usize::from(joined.is_none()) {
            return Err(format!("{source:?} gives {diagnostics:?}"));
        }
        Ok(())
    });
}

/// R-031: whether every value of `narrow` is one of `wide`, read from the names of the two.
fn integer_widens(narrow: Scalar, wide: Scalar) -> bool {
    let is_signed = |scalar: Scalar| scalar.name().starts_with('s');
    let bits = |scalar: Scalar| scalar.name()[1..].parse::<u32>().expect("an integer scalar's name ends in its width");
    narrow == wide || bits(narrow) < bits(wide) && (is_signed(wide) || !is_signed(narrow))
}

/// The most functions, and calls in one body, of a program `calls_generate` writes.
const CALLED_FUNCTIONS_MAX: u64 = 5;
const CALLS_MAX: u64 = 4;

/// A program that checks, whose functions share few names and call each other by argument type: its source, and each
/// function's symbol with where its name stands and where each call of it does.
fn calls_generate(random: &mut Random) -> (String, Vec<(String, u32, Vec<u32>)>) {
    let mut signatures: Vec<(String, &str)> = Vec::new();
    for _ in 0..=random.below(CALLED_FUNCTIONS_MAX) {
        let signature = (format!("f{}", random.below(3)), ["u32", "u64"][random.below(2) as usize]);
        if !signatures.contains(&signature) {
            signatures.push(signature);
        }
    }
    let symbol = |(name, written): &(String, &str)| (format!("main.{name}({written}) -> {written}"), 0, Vec::new());
    let mut functions: Vec<(String, u32, Vec<u32>)> = signatures.iter().map(symbol).collect();
    let mut source = "scope main;\n".to_owned();
    for (index, (name, written)) in signatures.iter().enumerate() {
        source.push_str("\nconst ");
        functions[index].1 = source.len() as u32;
        source.push_str(&format!("{name} := fn(value: {written}) -> {written} {{\n    return value"));
        let callees: Vec<usize> = (0..signatures.len()).filter(|&callee| signatures[callee].1 == *written).collect();
        for _ in 0..random.below(CALLS_MAX) {
            let callee = callees[random.below(callees.len() as u64) as usize];
            source.push_str(" + ");
            functions[callee].2.push(source.len() as u32);
            source.push_str(&format!("{}(value)", signatures[callee].0));
        }
        source.push_str(";\n};\n");
    }
    (source, functions)
}

/// Each function's definition is its name and its references are exactly the calls the program was written with, the
/// overloads of one name kept apart, R-340.
#[test]
fn query_references_are_the_calls_a_program_was_written_with() {
    let test = SeededTest::new("properties", "query_references_are_the_calls_a_program_was_written_with", 500);
    seeded_run(&test, |seed: Seed| {
        let (source, functions) = calls_generate(&mut Random::from_seed(seed));
        let database = database_with(&source);
        for (symbol, name, calls) in functions {
            let [target] = symbol_find(&database, &symbol)[..] else {
                return Err(format!("`{symbol}` is not one declaration of {source:?}"));
            };
            let defined = definition(&database, target).map(|location| location.start);
            if defined != Some(name) {
                return Err(format!("`{symbol}` is declared at {defined:?}, not {name}, in {source:?}"));
            }
            let found: Vec<u32> = references(&database, target).iter().map(|location| location.start).collect();
            if found != calls {
                return Err(format!("`{symbol}` is used at {found:?}, not {calls:?}, in {source:?}"));
            }
        }
        Ok(())
    });
}

/// What a file of a generated program makes public.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Exported {
    Function,
    Struct,
    Enum,
}

/// A generated file: how an import names it, its text, and its public names.
struct GeneratedFile {
    scope: String,
    source: String,
    exports: Vec<(String, Exported)>,
}

/// The most files between the one that declares everything and main.
const FILES_BETWEEN_MAX: u64 = 2;
const HANDED_ON_MAX: u64 = 4;

/// The files of a program that checks, main the last of two to four: the first declares functions, one overloaded at
/// times, a struct and an enum, and each later one takes some of an earlier one's names under few names of its own, by
/// aliases and by scope patterns, hands them on and uses them.
fn files_generate(random: &mut Random) -> Vec<(PathBuf, String)> {
    let mut files = vec![first_file_generate(random)];
    let between = random.below(FILES_BETWEEN_MAX + 1);
    for index in 0..=between {
        let scope = if index == between { "main".to_owned() } else { format!("m{index}") };
        let from = &files[random.below(files.len() as u64) as usize];
        let file = later_file_generate(random, scope, from);
        files.push(file);
    }
    files.into_iter().map(|file| (PathBuf::from(format!("/project/{}.nl", file.scope)), file.source)).collect()
}

fn first_file_generate(random: &mut Random) -> GeneratedFile {
    let mut source = "scope leaf;\n\npub const f0 := fn(value: u64) -> u64 {\n    return value;\n};\n".to_owned();
    if random.below(4) == 0 {
        source.push_str("\npub const f0 := fn(value: b8) -> b8 {\n    return value;\n};\n");
    }
    source.push_str("\npub const f1 := fn(value: u64) -> u64 {\n    return f0(value);\n};\n");
    source.push_str("\npub const T0 := struct {\n    width: u64;\n    height: u64;\n};\n");
    source.push_str("\npub const T1 := enum u8 {\n    left;\n    right;\n};\n");
    let exports =
        [("f0", Exported::Function), ("f1", Exported::Function), ("T0", Exported::Struct), ("T1", Exported::Enum)];
    let exports = exports.map(|(name, exported)| (name.to_owned(), exported)).to_vec();
    GeneratedFile { scope: ["leaf", "geo/leaf"][random.below(2) as usize].to_owned(), source, exports }
}

fn later_file_generate(random: &mut Random, scope: String, from: &GeneratedFile) -> GeneratedFile {
    let (directory, stem) = from.scope.rsplit_once('/').unwrap_or(("", &from.scope));
    let path = &from.scope;
    let import = if directory.is_empty() || random.below(2) == 0 {
        format!("const {stem} := scope \"{path}\";\n")
    } else {
        format!("const .{{ {stem} }} := scope \"{directory}\";\n")
    };
    let mut source = format!("scope {scope};\n\n{import}");
    let mut exports: Vec<(String, Exported)> = Vec::new();
    for _ in 0..=random.below(HANDED_ON_MAX) {
        let (name, exported) = &from.exports[random.below(from.exports.len() as u64) as usize];
        let letter = if *exported == Exported::Function { 'f' } else { 'T' };
        let own = match random.below(2) {
            0 => name.clone(),
            _ => format!("{letter}{}", random.below(3)),
        };
        if exports.iter().any(|(taken, _)| *taken == own) {
            continue;
        }
        source.push_str(&match random.below(3) {
            0 => format!("pub const {own} := {stem}.{name};\n"),
            _ if own == *name => format!("pub const .{{ {name} }} := scope \"{path}\";\n"),
            _ => format!("pub const .{{ {name} as {own} }} := scope \"{path}\";\n"),
        });
        exports.push((own, *exported));
    }
    let of_import = from.exports.iter().map(|(name, exported)| (format!("{stem}.{name}"), *exported));
    let used: Vec<(String, Exported)> = exports.iter().cloned().chain(of_import).collect();
    for (index, (name, exported)) in used.iter().enumerate() {
        source.push_str(&match exported {
            Exported::Function => format!(
                "\nconst use{index} := fn(value: u64) -> u64 {{\n    let given := {name}(value);\n    \
                 return {name}(given);\n}};\n"
            ),
            Exported::Struct => format!(
                "\nconst use{index} := fn(width: u64, held: {name}) -> {name} {{\n    let made := {name}.{{ width, \
                 height = held.height }};\n    return .{{ width = made.height, height = held.width }};\n}};\n"
            ),
            Exported::Enum => format!(
                "\nconst use{index} := fn(side: {name}) -> {name} {{\n    if side == {name}.left {{\n        \
                 return .right;\n    }}\n    return switch side {{\n        case .left: {{ {name}.right }};\n        \
                 case .right: {{ .left }};\n    }};\n}};\n"
            ),
        });
    }
    GeneratedFile { scope, source, exports }
}

/// New names a rename is asked for beside the program's own: free ones, the language's, the prelude's and no name.
const NEW_NAMES: [&str; 6] = ["renamed", "Renamed", "u32", "Option", "return", "_"];
/// One rename in this many at least must be done, of the programs of one file and of those of several, or the property
/// holds of nothing.
const RENAMED_SHARE: u64 = 10;

/// A file by its index and a byte of it.
#[derive(Clone, Copy, Debug)]
struct PlaceInFiles {
    file: usize,
    byte: u32,
}

/// The files of a program and the database that holds them.
struct FilesLoaded {
    files: Vec<(PathBuf, String)>,
    database: Database,
}

impl FilesLoaded {
    fn new(files: Vec<(PathBuf, String)>) -> FilesLoaded {
        let database = database_of(&files);
        FilesLoaded { files, database }
    }
}

/// The files after a rename, and where the first place that ends in the new name then has it.
fn renames_apply(
    program: &FilesLoaded,
    replacements: &[Replacement],
    new_name: &str,
) -> (Vec<(PathBuf, String)>, Option<PlaceInFiles>) {
    let mut first = None;
    let mut renamed = Vec::new();
    for (index, (path, source)) in program.files.iter().enumerate() {
        let is_here = |replacement: &&Replacement| program.database.path(replacement.location.file) == path;
        let mut ordered: Vec<&Replacement> = replacements.iter().filter(is_here).collect();
        ordered.sort_by_key(|replacement| replacement.location.start);
        let mut after = String::new();
        let mut copied = 0;
        for Replacement { location, text } in ordered {
            after.push_str(&source[copied..location.start as usize]);
            after.push_str(text);
            copied = location.end as usize;
            if first.is_none() && text.ends_with(new_name) {
                let byte = u32::try_from(after.len() - new_name.len()).expect("a generated file is small");
                first = Some(PlaceInFiles { file: index, byte });
            }
        }
        after.push_str(&source[copied..]);
        renamed.push((path.clone(), after));
    }
    (renamed, first)
}

/// What a rename at a place of a program writes, after the program checked.
fn rename_checked(
    FilesLoaded { files, database }: &FilesLoaded,
    place: PlaceInFiles,
    new_name: &str,
) -> Result<Result<Option<Vec<Replacement>>, String>, String> {
    let file_of = |path: &Path| database.file(path).expect("the program is loaded");
    for (path, _) in files {
        let unread = database.file_diagnostics(file_of(path));
        let diagnostics = database.file_check_diagnostics(file_of(path));
        if !unread.is_empty() || !diagnostics.is_empty() {
            return Err(format!("{unread:?} {diagnostics:?} in {files:#?}"));
        }
    }
    let renamed = name_renamable(database, file_of(&files[place.file].0), place.byte);
    Ok(renamed.and_then(|found| found.map(|found| rename_replacements(database, &found, new_name)).transpose()))
}

/// How a refusal ends that names a place without a meaning.
const REFUSED_BEHIND: [&str; 2] = ["so it could be left behind", "and no rename follows those yet"];

/// Whether a program writes `name` at a place that the checker gave no meaning.
fn is_written_without_meaning(database: &Database, files: &[(PathBuf, String)], name: &str) -> bool {
    files.iter().any(|(path, source)| {
        let file = database.file(path).expect("the program is loaded");
        let source = source.as_bytes();
        let tokens = lex(source);
        // The scope line at the top, `scope main;`, names the file.
        let below = source.iter().position(|&byte| byte == b';').expect("a generated file starts with its scope");
        let mut names = (0..tokens.count()).map(TokenIndex).filter(|&token| {
            tokens.kind(token) == TokenKind::Identifier && tokens.text(token, source) == name.as_bytes()
        });
        names.any(|name| {
            let start = tokens.range(name).start;
            start as usize > below && name_at(database, file, start).is_none()
        })
    })
}

/// A rename at any name of a program that checks leaves one that checks, whose new name means one thing at as many
/// places as the old one did, or it is refused, R-005.
#[test]
fn a_rename_leaves_a_program_that_checks_or_is_refused() {
    let test = SeededTest::new("properties", "a_rename_leaves_a_program_that_checks_or_is_refused", 1000);
    // Of the programs of one file, then of those of several.
    let (mut asked, mut done) = ([0; 2], [0; 2]);
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        let of_one = |source: String| vec![(PathBuf::from(SOURCE_PATH), source)];
        let files = match random.below(4) {
            0 => of_one(calls_generate(&mut random).0),
            1 => {
                let generated = program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD);
                of_one(String::from_utf8(generated.source).expect("a generated program is UTF-8"))
            }
            _ => files_generate(&mut random),
        };
        let name_draw = |random: &mut Random| {
            let file = random.below(files.len() as u64) as usize;
            let source = files[file].1.as_bytes();
            let tokens = lex(source);
            let is_name = |&token: &TokenIndex| tokens.kind(token) == TokenKind::Identifier;
            let names: Vec<TokenIndex> = (0..tokens.count()).map(TokenIndex).filter(is_name).collect();
            let name = names[random.below(names.len() as u64) as usize];
            let text = String::from_utf8_lossy(tokens.text(name, source)).into_owned();
            (PlaceInFiles { file, byte: tokens.range(name).start }, text)
        };
        let (place, _) = name_draw(&mut random);
        let new_name = match random.below(3) {
            0 => name_draw(&mut random).1,
            1 => NEW_NAMES[0].to_owned(),
            _ => NEW_NAMES[random.below(NEW_NAMES.len() as u64) as usize].to_owned(),
        };
        let kind = usize::from(files.len() > 1);
        asked[kind] += 1;
        let asked_for = format!("renaming what stands at {place:?} to `{new_name}` in {files:#?}");
        let program = FilesLoaded::new(files);
        let replacements = match rename_checked(&program, place, &new_name)? {
            Err(_) => return Ok(()),
            Ok(None) => return Err(format!("{asked_for} finds no name")),
            Ok(Some(replacements)) if replacements.is_empty() => return Ok(()),
            Ok(Some(replacements)) => replacements,
        };
        done[kind] += 1;
        let (after, first) = renames_apply(&program, &replacements, &new_name);
        let Some(first) = first else { return Err(format!("{asked_for} writes the name nowhere")) };
        let again = rename_checked(&FilesLoaded::new(after), first, "renamed_again")
            .map_err(|error| format!("{asked_for}: {error}"))?;
        // Beside a place of the new name that the checker gave no meaning, an enum's value for one, no way leads back.
        let is_behind = is_written_without_meaning(&program.database, &program.files, &new_name);
        if is_behind && again.as_ref().is_err_and(|reason| REFUSED_BEHIND.iter().any(|end| reason.ends_with(end))) {
            return Ok(());
        }
        let places = again.map(|places| places.map_or(0, |places| places.len()));
        if places != Ok(replacements.len()) {
            return Err(format!("{asked_for} changes {} places, and then {places:?}", replacements.len()));
        }
        Ok(())
    });
    // A replay of one seed runs that one alone.
    if asked.iter().sum::<u64>() >= test.seeds_full {
        let is_enough = |kind: usize| done[kind] * RENAMED_SHARE >= asked[kind];
        assert!(is_enough(0), "{done:?} of {asked:?} renames are done");
        assert!(is_enough(1), "{done:?} of {asked:?} renames are done");
    }
}

/// A `switch` whose struct pattern gives a field a new name or compares it with a constant, some of them wrongly, R-212.
fn struct_pattern_draw(random: &mut Random) -> String {
    let fields = ["= BOUND_3", "as BOUND_3", "= whole @ BOUND_3", "= below", "as below", "= whole @ below"];
    let mut field_draw = || fields[random.below(fields.len() as u64) as usize];
    let (across, down) = (field_draw(), field_draw());
    format!(
        "\nconst BOUND_3: u32 = 3;\n\nconst Place := struct {{\n    across: u32;\n    down: u32;\n}};\n\nconst placed := \
         fn(place: Place) -> u32 {{\n    return switch place {{\n        case .{{ across {across}, down {down} }}: 1;\n        \
         case _: 2;\n    }};\n}};\n"
    )
}

/// A program that checks today, or a generated one of the P1a core, at times with a struct pattern, with up to three
/// seeded mutations and at times without its `scope` line or with an outer file comment.
fn fixable_draw(random: &mut Random) -> Vec<u8> {
    let mut source = match random.below(4) {
        0 => program_generate(Seed(random.next_u64()), &GenerateOptions::STANDARD).source,
        _ => calls_generate(random).0.into_bytes(),
    };
    if random.below(4) == 0 {
        source.extend_from_slice(struct_pattern_draw(random).as_bytes());
    }
    match random.below(4) {
        0 => source = source.splitn(2, |byte| *byte == b'\n').nth(1).unwrap_or_default().to_vec(),
        1 => drop(source.splice(0..0, *b"/// about the file\n")),
        2 => source = String::from_utf8_lossy(&source).replacen("scope main;", "scope other;", 1).into_bytes(),
        _ => {}
    }
    for _ in 0..random.below(4) {
        let at = random.below(source.len() as u64 + 1) as usize;
        if random.below(3) == 0 {
            source.drain(at..(at + random.below(8) as usize + 1).min(source.len()));
        } else {
            let piece = PIECES[random.below(PIECES.len() as u64) as usize];
            source.splice(at..at, piece.iter().copied());
        }
    }
    source
}

/// `source` with one name in three padded, each at a place of its own. A word that touches the number before it is that
/// number's suffix, R-262, and no name.
fn names_padded(source: &[u8], random: &mut Random) -> Vec<u8> {
    let tokens = lex(source);
    let mut padded = Vec::with_capacity(source.len() * 2);
    let mut before = TokenKind::Eof;
    for token in (0..tokens.count()).map(TokenIndex) {
        let is_suffix = std::mem::replace(&mut before, tokens.kind(token)) == TokenKind::Number;
        let written = tokens.written(token, source);
        let next = source.get(tokens.range(token).end as usize);
        let has_room = tokens.kind(token) == TokenKind::Identifier && written.len() > 1 && !written.contains(&b'\\');
        if is_suffix || !has_room || matches!(next, Some(b'"' | b'\\')) || random.below(3) > 0 {
            padded.extend_from_slice(written);
            continue;
        }
        let (part, rest) = written.split_at(1 + random.below(written.len() as u64 - 1) as usize);
        padded.extend_from_slice(part);
        padded.push(b'\\');
        padded.resize(padded.len() + 1 + random.below(4) as usize, b' ');
        padded.extend_from_slice(rest);
    }
    padded
}

/// A message without the columns of the places it names, `main.nl:8:11`.
fn columns_drop(message: &str) -> String {
    let mut pieces = message.split("main.nl:");
    let mut dropped = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let (line, rest) = piece.split_once(':').unwrap_or((piece, ""));
        dropped.push_str(&format!("main.nl:{line}{}", rest.trim_start_matches(|digit: char| digit.is_ascii_digit())));
    }
    dropped
}

/// All that a program means, each part as a text without the columns it stands at: its errors with their edits, the
/// hints of an editor, the operators it marks and the IR of each function. What waits for a later phase is left out.
fn meaning_read(source: &[u8]) -> Vec<String> {
    let database = database_with(&String::from_utf8_lossy(source));
    let file = database.file(Path::new(SOURCE_PATH)).expect("the database holds the source");
    let whole = [0, u32::try_from(source.len()).expect("the source is short")];
    let mut meaning = Vec::new();
    let checked = supported_run(|| database.file_check_diagnostics(file)).unwrap_or_default();
    for diagnostic in database.file_diagnostics(file).iter().chain(&checked) {
        let Diagnostic { severity, code, message, labels, notes, edits, .. } = diagnostic;
        let labels: Vec<&str> = labels.iter().map(|label| label.text.as_str()).collect();
        // The edit that moves a scope line moves it as written.
        let text_of = |edit: &Edit| {
            let written = edit.text.as_bytes();
            if *code == Code::MissingScopeLine { name_joined(written).into_owned() } else { written.to_vec() }
        };
        let edits: Vec<_> = edits.iter().map(|edit| (edit.applicability, text_of(edit))).collect();
        meaning.push(columns_drop(&format!("{severity:?} {code:?} {message:?} {labels:?} {notes:?} {edits:?}")));
    }
    let kinds = HintKinds { types: true, arguments: true };
    for hint in supported_run(|| hints(&database, file, whole, kinds)).unwrap_or_default() {
        let shown = match &hint.shown {
            HintShown::Type { text, .. } | HintShown::Argument(text) => text,
        };
        meaning.push(shown.clone());
    }
    for operator in supported_run(|| user_operators(&database, file, whole)).unwrap_or_default() {
        meaning.push(String::from_utf8_lossy(&source[operator[0] as usize..operator[1] as usize]).into_owned());
    }
    for declaration in database.declarations(file) {
        let name = &database.declaration_key(declaration).name;
        let Some(input) = supported_run(|| database.function_input(declaration)).flatten() else {
            meaning.push(format!("{name} has no code"));
            continue;
        };
        let mut module = module_lower("padded", &[input], None);
        // A trap's place counts the padding before it.
        module.functions.iter_mut().for_each(|function| function.sites.clear());
        let codes = module.functions.iter().map(|function| function.hash(&module.symbols));
        meaning.push(format!("{name} {:?}", codes.collect::<Vec<_>>()));
    }
    meaning
}

#[test]
fn r122_a_program_with_padded_names_means_what_the_joined_one_does() {
    let test = SeededTest::new("properties", "r122_a_program_with_padded_names_means_what_the_joined_one_does", 1_000);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let joined = fixable_draw(&mut random);
        let padded = names_padded(&joined, &mut random);
        let [expected, found] = [&joined, &padded].map(|source| meaning_read(source));
        if expected == found {
            return Ok(());
        }
        Err(format!("{}\nmeans {found:#?}\nand joined {expected:#?}", String::from_utf8_lossy(&padded)))
    });
}

/// The declarations that the types of `literal_draw` name.
const LITERAL_TYPES: &str = "scope main;

const Size := struct {
    width: u32 = 2;
    height: u32;
};

const MaybeSize := ?Size;

const Sizes := Size[2];

const Shape := union {
    @implicit size: Size;
    @implicit counts: u32[2];
    @implicit name: String;
    empty;
};

const Held := union(T: type) {
    @implicit held: T;
    empty;
};
";

/// A type as it is written, and a value for it without a type of its own.
struct TypedValue {
    type_text: String,
    value: String,
}

impl TypedValue {
    fn named(name: &str, value: &str) -> Self {
        Self { type_text: name.to_owned(), value: value.to_owned() }
    }

    /// The type where a suffix may follow it.
    fn type_operand(&self) -> String {
        let is_prefixed = self.type_text.starts_with('?');
        if is_prefixed { format!("({})", self.type_text) } else { self.type_text.clone() }
    }
}

/// A type up to `depth` levels deep with a value, one in eight of another type.
fn typed_value_draw(random: &mut Random, depth: u32) -> TypedValue {
    let mut drawn = match random.below(if depth == 0 { 7 } else { 13 }) {
        0 => TypedValue::named("u32", "7"),
        1 => TypedValue::named("String", "\"text\""),
        2 => TypedValue::named("Size", ".{ height = 3 }"),
        3 => TypedValue::named("MaybeSize", ".{ width = 1, height = 3 }"),
        4 => TypedValue::named("Sizes", ".{ .{ height = 3 }, .{ height = 4 } }"),
        5 => TypedValue::named("Shape", ".{ height = 3 }"),
        6 => TypedValue::named("Shape", ".{ 1, 2 }"),
        form => {
            let inner = typed_value_draw(random, depth - 1);
            let TypedValue { type_text, value } = &inner;
            match form {
                7 => TypedValue::named(&format!("Option({type_text})"), value),
                8 => TypedValue::named(&format!("?{type_text}"), value),
                9 => TypedValue::named(&format!("Result({type_text}, String)"), value),
                10 => TypedValue::named(&format!("Held({type_text})"), value),
                11 => TypedValue::named(&format!("({type_text}, u8)[1]"), &format!(".{{ ({value}, 1) }}")),
                _ => TypedValue::named(&format!("{}[2]", inner.type_operand()), &format!(".{{ {value}, {value} }}")),
            }
        }
    };
    if random.below(8) == 0 {
        let others = [".{}", ".{ 1, 2, 3 }", ".{ width = 1 }", ".{ depth = 1 }", ".{ \"text\", \"text\" }"];
        drawn.value = others[random.below(others.len() as u64) as usize].to_owned();
    }
    drawn
}

/// One drawn literal in this many at least must check, or the property compares errors alone; over half measured.
const LITERALS_CHECKED_SHARE: u64 = 4;

/// `T.{ ... }` is the literal that `.{ ... }` is where `T` is expected, R-102: `nya format` writes the type of a `let`
/// or a `const` before its literal, and the program keeps its meaning, its errors among it.
#[test]
fn r102_a_literal_means_the_same_with_its_type_before_it() {
    let test = SeededTest::new("properties", "r102_a_literal_means_the_same_with_its_type_before_it", 1_000);
    let (mut drawn, mut checked) = (0, 0);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let literal = std::iter::repeat_with(|| typed_value_draw(&mut random, 3))
            .find(|literal| literal.value.starts_with('.') && !literal.type_text.starts_with('?'))
            .expect("draws go on without end");
        let TypedValue { type_text, value } = &literal;
        let declared = format!(
            "{LITERAL_TYPES}\nconst made := fn() -> {type_text} {{\n    const Local := {type_text};\n    \
             let local: Local = {value};\n    let value: {type_text} = {value};\n    return value;\n}};\n\n\
             const KEPT: {type_text} = {value};\n\nconst kept := fn() -> {type_text} {{\n    return KEPT;\n}};\n"
        );
        let formatted = format(declared.as_bytes(), FileId(0), "main").map_err(|refusal| refusal.to_string())?;
        let shown = String::from_utf8_lossy(&formatted);
        let placed = ["let local := Local.{".to_owned(), format!("let value := {type_text}.{{")];
        if let Some(lacking) = placed.iter().find(|placed| !shown.contains(placed.as_str())) {
            return Err(format!("{shown}\nlacks {lacking}"));
        }
        let [expected, found] = [declared.as_bytes(), &formatted].map(meaning_read);
        drawn += 1;
        checked += u64::from(!expected.iter().any(|part| part.starts_with("Error")));
        if expected == found {
            return Ok(());
        }
        Err(format!("{shown}\nmeans {found:#?}\nand with the type declared {expected:#?}"))
    });
    assert!(drawn < LITERALS_CHECKED_SHARE || checked * LITERALS_CHECKED_SHARE >= drawn, "{checked} of {drawn} check");
}

/// `nya <command>` over `source`: its exit code and the file afterwards.
fn command_over(platform: &Platform, command: &str, source: &[u8]) -> (u8, Vec<u8>) {
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let platform = Platform { console: Arc::new(SimulatedConsole::new()), ..platform.clone() };
    let code = cli::run(&[command, SOURCE_PATH].map(str::to_owned), &platform);
    (code, platform.files.read(Path::new(SOURCE_PATH)).expect("the source reads"))
}

/// Whether the text of `source` alone, no import loaded, gives a diagnostic with a certain edit.
fn certain_edit_in_text(source: &[u8]) -> bool {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, spirv_compile);
    database.apply_edit(&[PathBuf::from(SOURCE_PATH)], vec![SourceText::read(source.to_vec())]);
    let diagnostics = database.file_diagnostics(database.files()[0]);
    diagnostics.iter().flat_map(|diagnostic| &diagnostic.edits).any(|edit| edit.applicability == Applicability::Certain)
}

/// One drawn program in this many at least must be one `nya fix` changes, or the property holds of nothing; one in
/// two measured, 588 of 1 000.
const FIX_CHANGED_SHARE: u64 = 10;
/// Below this many programs, a replayed seed, the share says nothing.
const FIX_SHARED_INPUTS_MIN: u64 = 100;

/// `nya fix` never turns a program that checks into one that does not, its output parses at least as well as its
/// input, and a second run changes nothing and exits the same, R-141. All of it holds of a run a later phase's form
/// ends too, which changes a file only where the file's own text gives a certain edit, unless `nya check` reports an
/// error of it.
#[test]
fn fix_breaks_no_program_and_is_idempotent() {
    let test = SeededTest::new("properties", "fix_breaks_no_program_and_is_idempotent", 1_000);
    let errors = |source: &[u8]| parse(source, FileId(0), "main").diagnostics.len();
    let (mut drawn, mut changed) = (0, 0);
    seeded_run(&test, |seed: Seed| {
        let source = fixable_draw(&mut Random::from_seed(seed));
        let platform = platform_with_std(seed);
        let shown = String::from_utf8_lossy(&source).into_owned();
        let (checked, _) = command_over(&platform, "check", &source);
        let (code, fixed) = command_over(&platform, "fix", &source);
        drawn += 1;
        changed += u64::from(fixed != source);
        if !matches!(code, 0..=2) {
            return Err(format!("nya fix exits {code} over {shown:?}"));
        }
        let after = String::from_utf8_lossy(&fixed).into_owned();
        if (checked, code) == (2, 2) && fixed != source && !certain_edit_in_text(&source) {
            return Err(format!(
                "a run that ended early turned {shown:?}, whose text has no certain edit, into {after:?}"
            ));
        }
        if checked == 0 && code != 0 {
            return Err(format!("{shown:?} checks and {after:?} does not"));
        }
        if errors(&fixed) > errors(&source) {
            return Err(format!("{after:?} parses worse than {shown:?}"));
        }
        let (rechecked, _) = command_over(&platform, "check", &fixed);
        if rechecked != code {
            return Err(format!("nya fix exits {code} and nya check {rechecked} over {after:?}"));
        }
        let (again, twice) = command_over(&platform, "fix", &fixed);
        if (again, &twice) != (code, &fixed) {
            return Err(format!("a second run turns {after:?} into {:?}", String::from_utf8_lossy(&twice)));
        }
        Ok(())
    });
    assert!(
        drawn < FIX_SHARED_INPUTS_MIN || changed * FIX_CHANGED_SHARE >= drawn,
        "nya fix changes {changed} of {drawn} programs"
    );
}

/// Texts an edit inserts: characters of one to four UTF-8 bytes and one and two UTF-16 units, and each line end.
const EDIT_PIECES: &[&str] =
    &["x", "\u{e4}", "\u{20ac}", "\u{1d11e}", "\n", "\r\n", "\r", "// ", "\"", ";", " := 1;\n", "{", "}"];
const EDIT_COUNT_MAX: u64 = 6;
const EDIT_REMOVED_MAX: u64 = 12;

/// The edits of a generated program's type hints, all taken, give a program that checks as before and has no type hint
/// left, R-437.
#[test]
fn hint_edits_write_the_types_the_checker_found() {
    let test = SeededTest::new("properties", "hint_edits_write_the_types_the_checker_found", 200);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut source = calls_generate(&mut random).0;
        source.push_str("\nconst holds := fn(value: u32, wide: u64) -> u64 {\n");
        let mut values = vec![("value".to_owned(), "u32"), ("wide".to_owned(), "u64")];
        for index in 0..=random.below(CALLS_MAX) {
            let (copied, written) = values[random.below(values.len() as u64) as usize].clone();
            let value = if random.below(2) == 0 { copied.clone() } else { format!("{copied} + {copied}") };
            source.push_str(&format!("    let v{index} := {value};\n"));
            values.push((format!("v{index}"), written));
        }
        source.push_str("    return wide;\n};\n");
        let types_of = |source: &str| {
            let database = database_with(source);
            let file = database.file(Path::new(SOURCE_PATH)).expect("the database holds the source");
            let kinds = HintKinds { types: true, arguments: false };
            (database.file_check_diagnostics(file).len(), hints(&database, file, [0, source.len() as u32], kinds))
        };
        let (diagnostics, found) = types_of(&source);
        if found.len() != values.len() - 2 {
            return Err(format!("{found:?} is no hint for each `let` of {source:?}"));
        }
        let mut written = source.clone();
        for hint in found.iter().rev() {
            let HintShown::Type { edit: Some(edit), .. } = &hint.shown else {
                return Err(format!("{hint:?} has no edit in {source:?}"));
            };
            written.replace_range(edit.replaced[0] as usize..edit.replaced[1] as usize, &edit.text);
        }
        match types_of(&written) {
            (after, left) if after == diagnostics && left.is_empty() => Ok(()),
            after => Err(format!("{written:?} gives {after:?}, {source:?} gave {diagnostics} diagnostics")),
        }
    });
}

/// A document changed by random ranged changes, positions in UTF-16 over characters of every width, answers as one
/// opened with the last text, and its formatting's edits give the formatter's text, R-005, R-081.
#[test]
fn language_server_edits_equal_a_fresh_open() {
    let test = SeededTest::new("properties", "language_server_edits_equal_a_fresh_open", 50);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut texts =
            vec![String::from_utf8_lossy(&program_generate(seed, &GenerateOptions::STANDARD).source).into_owned()];
        for _ in 0..=random.below(EDIT_COUNT_MAX) {
            let mut characters: Vec<char> = texts[texts.len() - 1].chars().collect();
            let start = random.below(characters.len() as u64 + 1) as usize;
            let end = (start + random.below(EDIT_REMOVED_MAX) as usize).min(characters.len());
            let piece = EDIT_PIECES[random.below(EDIT_PIECES.len() as u64) as usize];
            characters.splice(start..end, piece.chars());
            texts.push(characters.into_iter().collect());
        }
        fuzz::targets::language_server_edits(&texts, seed);
        Ok(())
    });
}

/// A generator of bodies `fuzz::evaluate` runs: every control form, patterns with constants, `mut` ones, jumps out
/// of loops and labelled blocks by name and without, and calls whose log is the order of evaluation.
struct Forms<'random> {
    random: &'random mut Random,
    out: String,
    /// The open loops and labelled blocks, `true` for a loop, by their number.
    open: Vec<(u32, bool)>,
    /// The integers in reach.
    integers: Vec<String>,
    count: u32,
}

/// The number of a loop without a name in `Forms::open`.
const UNNAMED: u32 = 0;

impl Forms<'_> {
    fn number(&mut self) -> u32 {
        self.count += 1;
        self.count
    }

    fn integer(&mut self) -> String {
        match self.random.below(4) {
            0 => format!("n{}()", self.number()),
            1 => self.random.below(5).to_string(),
            2 => "LEVEL".to_owned(),
            _ => self.integers[self.random.below(self.integers.len() as u64) as usize].clone(),
        }
    }

    /// Conditions joined by one boolean operator, some negated, parentheses around the nested ones.
    fn condition(&mut self, depth: u32) -> String {
        let operator = [" and ", " or "][self.random.below(2) as usize];
        let parts: Vec<String> = (0..=self.random.below(3))
            .map(|_| {
                let not = if self.random.below(4) == 0 { "not " } else { "" };
                let part = match self.random.below(4) {
                    0 if depth > 0 => format!("({})", self.condition(depth - 1)),
                    1 => format!("{} < {}", self.integer(), self.integer()),
                    2 => format!("{} == {}", self.integer(), self.integer()),
                    _ => format!("b{}({})", self.number(), self.integer()),
                };
                format!("{not}{part}")
            })
            .collect();
        parts.join(operator)
    }

    /// A pattern that may fail with the value it matches, and the names it binds.
    fn matched(&mut self) -> (String, String, Vec<String>) {
        let number = self.number();
        let name = format!("v{number}");
        let argument = self.integer();
        match self.random.below(5) {
            0 => (".some(LEVEL)".to_owned(), format!("o{number}({argument})"), Vec::new()),
            1 => (".none".to_owned(), format!("o{number}({argument})"), Vec::new()),
            2 => {
                let pattern = format!(".{{ level, port = .some({name}) }}");
                (pattern, format!("s{number}({argument})"), vec!["level".to_owned(), name])
            }
            3 => (format!("({name}, LEVEL)"), format!("t{number}({argument})"), vec![name]),
            _ => (format!(".some({name})"), format!("o{number}({argument})"), vec![name]),
        }
    }

    /// A block of statements with these integers more in reach, `value` its last expression.
    fn block(&mut self, depth: u32, names: &[String], value: Option<&str>) {
        let reach = self.integers.len();
        self.integers.extend_from_slice(names);
        self.out.push_str("{ ");
        for _ in 0..=self.random.below(2) {
            self.statement(depth);
        }
        self.out.push_str(value.unwrap_or_default());
        self.out.push_str(" } ");
        self.integers.truncate(reach);
    }

    /// `if`'s and `while`'s condition with the names its `let`s bind: a condition alone, or up to four entries, plain
    /// ones and `let`s in any order, each reading the names of those before it.
    fn opened(&mut self) -> Vec<String> {
        let entries: Vec<bool> = (0..=self.random.below(4)).map(|_| self.random.below(2) == 0).collect();
        if !entries.contains(&true) {
            let condition = self.condition(2);
            self.out.push_str(&format!("{condition} "));
            return Vec::new();
        }
        let reach = self.integers.len();
        let entries: Vec<String> = entries
            .into_iter()
            .map(|binds| {
                if binds {
                    let (pattern, value, names) = self.matched();
                    self.integers.extend(names);
                    return format!("let {pattern} := {value}");
                }
                match self.random.below(3) {
                    0 => format!("not ({})", self.condition(1)),
                    1 => format!("({})", self.condition(1)),
                    _ => format!("{} < {}", self.integer(), self.integer()),
                }
            })
            .collect();
        self.out.push_str(&format!("{} ", entries.join(" and ")));
        self.integers.split_off(reach)
    }

    fn statement(&mut self, depth: u32) {
        self.statement_write(depth);
        // A name on the line of a form's `}` would go on with it, R-270.
        self.out.push('\n');
    }

    fn statement_write(&mut self, depth: u32) {
        let choice = if depth == 0 { 6 + self.random.below(7) } else { self.random.below(28) };
        let number = self.number();
        match choice {
            0 | 1 => {
                self.out.push_str("if ");
                let names = self.opened();
                self.block(depth - 1, &names, None);
                if self.random.below(2) == 0 {
                    self.out.push_str("else if ");
                    let names = self.opened();
                    self.block(depth - 1, &names, None);
                }
                if self.random.below(2) == 0 {
                    self.out.push_str("else ");
                    self.block(depth - 1, &[], None);
                }
            }
            2 => {
                let is_labelled = self.random.below(2) == 0;
                let label = if is_labelled { format!(":x{number}") } else { String::new() };
                self.out.push_str(&format!("while{label} "));
                let names = self.opened();
                self.out.push_str("limit iterations 6 ");
                self.open.push((if is_labelled { number } else { UNNAMED }, true));
                self.block(depth - 1, &names, None);
                self.open.pop();
            }
            3 => {
                let end = self.integer();
                self.out.push_str(&format!("for x{number} in 0..{end} "));
                self.open.push((number, true));
                self.block(depth - 1, &[format!("x{number}")], None);
                self.open.pop();
            }
            4 => {
                self.out.push_str(&format!("let y{number} := block:x{number} "));
                self.open.push((number, false));
                let value = self.integer();
                self.block(depth - 1, &[], Some(&value));
                self.open.pop();
                self.out.push_str("; ");
                self.integers.push(format!("y{number}"));
            }
            5 => {
                let condition = self.condition(1);
                self.out.push_str(&format!("let y{number} := if {condition} "));
                let value = self.integer();
                self.block(depth - 1, &[], Some(&value));
                self.out.push_str("else ");
                let value = self.integer();
                self.block(depth - 1, &[], Some(&value));
                self.out.push_str("; ");
                self.integers.push(format!("y{number}"));
            }
            6 => {
                self.out.push_str(&format!("let mut (y{number}, z{number}) := t{number}() else {{ return; }}; "));
                let value = self.integer();
                self.out.push_str(&format!("y{number} = {value}; z{number} = y{number} + 1; "));
                self.integers.extend([format!("y{number}"), format!("z{number}")]);
            }
            7 => {
                let (pattern, value, names) = self.matched();
                let leaves = if self.open.iter().any(|&(_, is_loop)| is_loop) { "continue" } else { "return" };
                if self.random.below(6) == 0 {
                    // One that may go on, which the core marks.
                    self.out.push_str(&format!("let {pattern} := {value} else "));
                    self.block(depth.saturating_sub(1), &[], None);
                    self.out.push_str("; ");
                    self.integers.extend(names);
                    return;
                }
                self.out.push_str(&format!("let {pattern} := {value} else {{ {leaves}; }}; "));
                self.integers.extend(names);
            }
            8 | 9 if !self.open.is_empty() => {
                let (target, is_loop) = self.open[self.random.below(self.open.len() as u64) as usize];
                let condition = self.condition(0);
                let jump = match (is_loop, self.random.below(3)) {
                    (false, _) => format!("break x{target} {}", self.integer()),
                    (true, 0) if target == UNNAMED => "continue".to_owned(),
                    (true, _) if target == UNNAMED => "break".to_owned(),
                    (true, 0) => format!("break x{target}"),
                    (true, 1) => format!("continue x{target}"),
                    (true, _) => "break".to_owned(),
                };
                self.out.push_str(&format!("if {condition} {{ {jump}; }} "));
            }
            10 => {
                let condition = self.condition(2);
                self.out.push_str(&format!("use({condition}); "));
            }
            11 => {
                let [first, second] = [self.integer(), self.integer()];
                // A bare name behind the form's word and before another name is a word of the form.
                self.out.push_str(&format!("total = (weigh ({first}) against {second}); "));
            }
            12 if depth > 0 => {
                let condition = self.condition(1);
                self.out.push_str(&format!("unless {condition} "));
                self.block(depth - 1, &[], None);
            }
            13 if depth > 0 => {
                let condition = self.condition(1);
                self.out.push_str(&format!("until {condition} "));
                self.open.push((UNNAMED, true));
                self.block(depth - 1, &[], None);
                self.open.pop();
            }
            15 if depth > 0 => {
                let value = self.integer();
                self.out.push_str(&format!("drop ({value}) "));
                self.block(depth - 1, &[], None);
            }
            16 => {
                let (value, condition) = (self.integer(), self.condition(1));
                self.out.push_str(&format!("total = (late ({value}) past ({condition})); "));
            }
            17 if depth > 0 => {
                let (pattern, value, names) = self.matched();
                let reach = self.integers.len();
                self.integers.extend_from_slice(&names);
                let guard = format!("{} < {} and not ({})", self.integer(), self.integer(), self.condition(1));
                self.integers.truncate(reach);
                self.out.push_str(&format!("when let {pattern} := {value} and {guard} "));
                self.block(depth - 1, &names, None);
            }
            18 if depth > 0 => {
                let condition = self.condition(1);
                let (pattern, value, names) = self.matched();
                self.out.push_str(&format!("when ({condition}) and let {pattern} := {value} "));
                self.block(depth - 1, &names, None);
            }
            19 if depth > 0 => {
                let condition = self.condition(1);
                self.out.push_str(&format!("either ({condition}) "));
                self.block(depth - 1, &[], None);
                self.out.push_str("or_else ");
                if self.random.below(2) == 0 {
                    self.out.push_str("if ");
                    let names = self.opened();
                    self.block(depth - 1, &names, None);
                } else {
                    self.block(depth - 1, &[], None);
                }
            }
            20 | 21 => {
                let (pattern, value, _) = self.matched();
                let form = if choice == 20 { "take" } else { "hand" };
                self.out.push_str(&format!("{form} {pattern} from {value}; "));
            }
            22 => {
                let value = self.integer();
                self.out.push_str(&format!("pair (total) beside (block:x{number} {{ total = {value}; {value} }}); "));
            }
            23 => {
                let value = self.integer();
                self.out.push_str(&format!("tie (y{number}) to ({value}); "));
                self.integers.push(format!("y{number}"));
            }
            24 => {
                self.out.push_str(&format!("tie (y{number}, z{number}) to t{number}(); "));
                self.integers.extend([format!("y{number}"), format!("z{number}")]);
            }
            // Blocks used as values whose last value a `;` discards.
            25 => {
                let [first, second] = [self.condition(1), self.condition(1)];
                self.out.push_str(&format!("use(if {first} {{ {second}; }} else {{ {first}; }}); "));
            }
            26 if depth > 0 => {
                let condition = self.condition(2);
                self.out.push_str(&format!("use(block:x{number} "));
                self.block(depth - 1, &[], Some(&format!("{condition};")));
                self.out.push_str("); ");
            }
            27 if depth > 0 => {
                let value = self.integer();
                self.out.push_str("use((quiet ");
                self.block(depth - 1, &[], Some(&value));
                self.out.push_str(")); ");
            }
            14 if depth > 0 => {
                self.out.push_str("twice ");
                self.block(depth - 1, &[], None);
            }
            _ => {
                let value = self.integer();
                self.out.push_str(&format!("total = {value}; "));
            }
        }
    }
}

/// Each form of a program's own, R-268, beside what it is there to catch, runs in its core as it was written: a shape
/// the evaluator does not run fails, as one it runs otherwise does.
#[test]
fn expand_runs_every_form_of_a_program() {
    let cases = [
        ("unless", "unless b(1) or b(2) { use(1); }"),
        ("until", "until b(1) { use(1); if b(2) { break; } }"),
        ("twice", "twice { use(n()); }"),
        ("weigh", "use(weigh (n(1)) against (n(2)));"),
        ("drop", "drop n(1) { use(2); }"),
        ("late", "use(late n(1) past b(2));"),
        ("late", "for x in 0..3 { late n(x) past not b(2) and b(3); }"),
        ("last", "use(last (n(1)));"),
        ("when", "when let .some(x) := o() and x > 1 and b(2) { use(x); }"),
        ("when", "when let .some(x) := o() and not b(x) and let .some(y) := o(x) and y < 4 { use(y); }"),
        ("when", "when b(1) and let .some(x) := o() and x > 1 { use(x); }"),
        ("either", "either b(1) { use(1); } or_else { use(2); }"),
        ("either", "either b(1) { use(1); } or_else if b(2) { use(2); } else { use(3); }"),
        ("either", "either b(1) { use(1); } or_else if let .some(x) := o() and x > 1 { use(x); }"),
        ("take", "take .some(x) from o();"),
        ("take", "take .none from o();"),
        ("hand", "hand .some(x) from o();"),
        ("hand", "hand (x, y) from t();"),
        ("hand", "hand .none from o();"),
        ("pair", "let mut x := 1; pair (x) beside (block:b { x = 2; 3 });"),
        ("quiet", "use((quiet { 3 }));"),
        ("quiet", "use(block:b { quiet { b(1) } });"),
        ("tie", "tie (x) to n(); use(x);"),
        ("tie", "tie (x, y) to t(); use(x, y);"),
        // A `break` in a bound leaves the loop around the one it bounds.
        (
            "while",
            "while:x b(1) limit iterations 5 { while b(2) limit iterations (if b(3) { break; } else { 2 }) { use(1); } }",
        ),
        (
            "for",
            "for y in 0..4 { loop limit iterations (if b(3) { continue; } else { 2 }) { use(y); break; } if b(1) {} }",
        ),
    ];
    let failed = |(form, body): (&str, &str)| {
        let source = format!("scope main;\n\n{USER_FORMS}const main := fn() {{ {body} }};\n");
        match expand_compare(source.as_bytes()) {
            Ok(ExpandCounts { unread: None, forms, .. }) if forms.contains(form) => None,
            Ok(counts) => Some(format!("{body} does not run: {counts:?}")),
            Err(broken) => Some(format!("{body}: {broken}")),
        }
    };
    let failures: Vec<String> = cases.into_iter().filter_map(failed).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// A path through the end of a `let`'s `else`, R-212, is the program's error, which the core tree marks for the
/// checker, whatever the pattern binds and whoever wrote the `let`.
#[test]
fn expand_marks_an_else_that_goes_on() {
    let run = |body: &str| {
        let source = format!("scope main;\n\n{USER_FORMS}const main := fn() {{ {body} }};\n");
        expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{body}: {broken}"))
    };
    for body in [
        "let .some(v) := o() else { 0 }; use(v);",
        "let .none := o() else { log(); }; use(1);",
        "let .some(v) := o() else { if b() { return; } }; use(v);",
        "unless false { let .some(v) := o() else { b(2) and b(3); }; use(v); }",
    ] {
        let counts = run(body);
        assert!(counts.else_ends > 0 && counts.unread.is_none(), "{body}: {counts:?}");
    }
    assert_eq!(run("let .some(v) := o() else { if b() { return; } else { return; } }; use(v);").else_ends, 0);
}

/// Every place a diagnostic of an expansion names, its edits among them, is in the user's text, `spans_hold`, R-272,
/// whichever pass found it.
#[test]
fn expand_diagnostics_lie_in_the_file_they_name() {
    let forms = "const (w _ {_}) := fn($c: meta.Code, $b: meta.Code) -> meta.Code {
    return quote { if $c and let .some(x) := o() { $b } };
};
";
    for body in ["w a and b or c { a(); }", "w (a) { a(); } break;", "if let .some(x) := o() or b { a(); }"] {
        let source = format!("scope main;\n\n{USER_FORMS}{forms}const main := fn() {{ {body} }};\n");
        expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{body}: {broken}"));
    }
}

/// A `requires` clause stands before the function's body, so what a form in it expands to, a `switch` with braces, stands
/// in parentheses there, alone and as an entry, and reads back.
#[test]
fn expand_puts_a_form_of_a_requires_clause_in_parentheses() {
    let conditions =
        ["not is_small(T)", "not is_small(T) and T != void", "T != void and not is_small(T)", "is_small(not true)"];
    for condition in conditions {
        let source = format!("scope main;\n\nconst keep := fn(value: $T)\nrequires {condition}\n{{\n}};\n");
        let counts = expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{condition}: {broken}"));
        assert_eq!(counts.uses, 1, "{condition}");
    }
}

/// A body without its `}` swallowed the declarations below it, so the forms in it are not expanded: what stands behind
/// them is not known. The fuzz target `expand` found the first.
#[test]
fn expand_leaves_a_body_left_open_alone() {
    for body in ["if a {\n        return;", "if a {\n        return;g;", "if a {\n        return;\n    }"] {
        let source = format!("scope main;\n\nconst open := fn(a: bool) {{\n    {body}\n\nconst last := 1;\n");
        let counts = expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{body}: {broken}"));
        assert_eq!(counts.uses, 0, "{body}");
    }
}

/// The core puts a membership test that a template places in parentheses, so that it reads back, R-084.
#[test]
fn expand_reads_a_membership_test_back_under_not_and_or() {
    let conditions = [
        ("T: Formattable", 0),
        ("not T: Formattable", 1),
        ("T != void and not T: Formattable", 1),
        ("(T: Numeric or T == b8)", 1),
        ("(T == b8 or not T: Ordered + Hashable)", 2),
    ];
    for (condition, uses) in conditions {
        let source = format!("scope main;\n\nconst keep := fn(value: $T)\nrequires {condition}\n{{\n}};\n");
        let counts = expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{condition}: {broken}"));
        assert_eq!(counts.uses, uses, "{condition}");
    }
}

/// A missing `;` and a malformed literal leave their declaration whole, so it expands and its core has them as the source
/// does: that is no fault of the expansion.
#[test]
fn expand_keeps_the_errors_a_declaration_is_whole_with() {
    for body in ["if b(1) { return n(2) }", "let x := b(1) and b(2)\n use(3);", "if b(1) { use(0x); }"] {
        let source = format!("scope main;\n\nconst main := fn() {{ {body} }};\n");
        let counts = expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{body}: {broken}"));
        assert_eq!(counts.uses, 1, "{body}");
    }
}

/// What a form expands to reads back wherever the parser takes the form: every place of an expression in the grammar,
/// each with every form that has a value.
#[test]
fn expand_reads_back_in_every_place_of_an_expression() {
    let forms = [
        "not b(1)",
        "b(1) and b(2)",
        "b(1) or b(2)",
        "if b(1) { 1 } else { 2 }",
        "if b(1) and b(2) { 1 } else { 2 }",
        "if let .some(x) := o() { x } else { 2 }",
        "if let .some(x) := o() and x > 1 { x } else { 2 }",
        "weigh (n(1)) against (n(2))",
        "late n(1) past b(2)",
        "last (n(1))",
        "quiet { 3 }",
        "sum(1)",
        "chosen(1)",
    ];
    let failures: Vec<String> = EXPRESSION_PLACES
        .iter()
        .flat_map(|place| {
            let mut taken = 0;
            let mut failures = Vec::new();
            for form in forms.iter().flat_map(|form| [(*form).to_owned(), format!("({form})")]) {
                let source = format!("scope main;\n\n{USER_FORMS}{MACROS}{}\n", place.replace('@', &form));
                if parse(source.as_bytes(), FileId(0), "main").has_errors() {
                    continue;
                }
                match expand_compare(source.as_bytes()) {
                    Ok(counts) => taken += u64::from(counts.uses > 0),
                    Err(broken) => failures.push(format!("{form} in {place}: {broken}")),
                }
            }
            if taken == 0 && failures.is_empty() {
                failures.push(format!("no form expands in {place}"));
            }
            failures
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

const MACROS: &str = "const sum := fn(value: u32) -> meta.Code {
    return quote { $value + 1 };
};
const chosen := fn(value: u32) -> meta.Code {
    return quote { switch $value { case 1: { 2 }; case _: { 3 }; } };
};
";

/// Every place the grammar has an expression in, `@` standing for it.
const EXPRESSION_PLACES: [&str; 65] = [
    "const main := @;",
    "const main: @ = 1;",
    "const main: Array(u32, @) = 1;",
    "const main := fn(value: u32 = @) {};",
    "const main := fn(value: @) {};",
    "const main := fn(value: Array(u32, @)) {};",
    "const main := fn() -> @ {};",
    "const main := fn() -> Array(u32, @) {};",
    "const main := fn() -> (value: @, other: u32) {};",
    "const main := fn() limit depth @ {};",
    "const main := fn() limit calls 3 and depth @ {};",
    "const main := fn() limit depth 1 + @ {};",
    "const main := fn(value: $T) requires @ {};",
    "const main := fn(value: $T) requires T != void and @ {};",
    "const main := fn(value: $T) requires @ and T != void {};",
    "const main := fn(value: $T) requires T: @ {};",
    "const main := fn(value: $T) requires T: @ and T != void {};",
    "const main := fn(value: $T) requires (T != void or @) {};",
    "const main := fn(value: $T) requires 1 == @ {};",
    "const main := fn(value: $T) requires T: Array(u32, @) {};",
    "const main := struct { field: u32 = @; };",
    "const main := struct { field: @; };",
    "const main := struct { field: Array(u32, @); };",
    "const main := struct(T: type) { field: T; } requires @;",
    "const main := enum { one = @; };",
    "const main := distinct @;",
    "const main := distinct u32 requires @;",
    "const main := fn() { @; };",
    "const main := fn() -> u32 { @ };",
    "const main := fn() { let x := @; };",
    "const main := fn() { let x: @ = 1; };",
    "const main := fn() { let x := 1 requires @; };",
    "const main := fn() { let mut x := 1; x = @; };",
    "const main := fn() { let mut x := 1; x += @; };",
    "const main := fn() { return @; };",
    "const main := fn() { block:a { break a @; } };",
    "const main := fn() { defer @; };",
    "const main := fn() { let .some(x) := @ else { return; }; };",
    "const main := fn() { if @ { use(1); } };",
    "const main := fn() { if b(1) and @ { use(1); } };",
    "const main := fn() { if let .some(x) := @ { use(x); } };",
    "const main := fn() { if let .some(x) := o() and @ { use(x); } };",
    "const main := fn() { while @ { use(1); } };",
    "const main := fn() { while b(1) limit iterations @ { use(1); } };",
    "const main := fn() { loop limit iterations @ { use(1); } };",
    "const main := fn() { for x in @ { use(x); } };",
    "const main := fn() { for x in 0..@ { use(x); } };",
    "const main := fn() { switch @ { case 1: { use(1); }; case _: {}; } };",
    "const main := fn() { switch n(1) { case x if @: { use(1); }; case _: {}; } };",
    "const main := fn() { unless @ { use(1); } };",
    "const main := fn() { either b(1) { use(1); } or_else @ };",
    "const main := fn() { use(@); };",
    "const main := fn() { use((1, @)); };",
    "const main := fn() { use(.{ value = @ }); };",
    "const main := fn() { use(u32.(@)); };",
    "const main := fn() { use(a[@]); };",
    "const main := fn() { use(a[1..@]); };",
    "const main := fn() { use(@ + 1); };",
    "const main := fn() { use(1 + @); };",
    "const main := fn() { use(@ == 1); };",
    "const main := fn() { use(1 == @); };",
    "const main := fn() { use(-@); };",
    "const main := fn() { use(@.field); };",
    "const main := fn() { use(@(1)); };",
    "const main := fn() { use(@[1]); };",
];

/// A chain nests one core level per operand, which the parser's own bound of 256 does not read back.
#[test]
fn expand_compare_holds_a_core_deeper_than_the_parser_reads() {
    let chain = vec!["b(1)"; 300].join(" and ");
    let source = format!("scope main;\n\nconst main := fn() -> b8 {{ {chain} }};\n");
    let counts = expand_compare(source.as_bytes()).unwrap_or_else(|broken| panic!("{broken}"));
    assert_eq!(counts.uses, 299);
}

/// Any nesting of the control forms expands to core forms alone, R-275, whose tree, origins and jumps hold, whose text
/// parses to that tree and which run as they were written, `fuzz::evaluate::expand_compare`.
#[test]
fn expand_generated_forms_to_their_core() {
    let test = SeededTest::new("properties", "expand_generated_forms_to_their_core", 500);
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        // `first` is also the name of a temporary of `weigh`, which never captures it.
        let integers = vec!["total".to_owned(), "first".to_owned()];
        let mut forms = Forms { random: &mut random, out: String::new(), open: Vec::new(), integers, count: 0 };
        for _ in 0..4 {
            forms.statement(4);
        }
        let body = forms.out;
        let source = format!(
            "scope main;\n\nconst LEVEL: u32 = 3;\n\n{USER_FORMS}const main := fn() {{ let mut total := 0; let first := 2; {body}}};\n"
        );
        let counts = expand_compare(source.as_bytes()).map_err(|broken| format!("{source}: {broken}"))?;
        let has_forms = ["if ", "while", "for ", "else ", " and ", " or "].iter().any(|word| body.contains(word));
        match counts {
            ExpandCounts { uses: 0, .. } if has_forms => Err(format!("no form of {source} expanded")),
            ExpandCounts { unread: Some(stop), .. } if !matches!(stop, Stop::Unsupported(LONG_RUN)) => {
                Err(format!("the evaluator does not run {source}: {stop:?}"))
            }
            _ => Ok(()),
        }
    });
}
