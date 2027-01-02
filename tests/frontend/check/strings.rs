//! Strings and characters, R-100, R-106 to R-112: their literals, what they compare, slice and walk as, and `switch` over
//! them.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{
    SOURCE_PATH, check_alone, check_beside, check_error_text, check_run, expected, platform_with_std,
    text_certain_edits_applied,
};

#[test]
fn r106_string_literal_is_utf8_with_escapes_and_alone_takes_a_pointer() {
    let platform = platform_with_std(Seed(0));
    let variable = b"scope main;\n\n@c_import const puts: fn(bytes: *u8) -> s32;\n\nconst work := fn(text: String) {\n    let written := puts(text);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, variable);
    assert_eq!((code, diagnostics.len()), (1, 1), "only a literal takes *u8: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the argument");
    let escape = b"scope main;\n\nconst text := fn() -> String {\n    return \"a\\q\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, escape);
    assert_eq!((code, diagnostics.len()), (1, 1), "an unknown escape is one error: {diagnostics:?}");
    let invalid = b"scope main;\n\nconst text := fn() -> String {\n    return \"\xff\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, invalid);
    assert_eq!((code, diagnostics.len()), (1, 1), "invalid UTF-8 is one error: {diagnostics:?}");
    let escapes =
        b"scope main;\n\nconst text := fn() -> String {\n    return \"\\n\\t\\0\\\\\\\"\\'\\u{1F600}\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, escapes);
    assert_eq!((code, diagnostics.len()), (0, 0), "every escape of R-106 checks: {diagnostics:?}");
}

/// `String` attaches `==` and `!=` with R-110, which read their operands through pointers, R-283. Its order waits
/// for `Order` and `String.compare`, so it is no mistake meanwhile.
#[test]
fn strings_compare_for_equality_and_their_order_waits() {
    const WAITS: (u8, &str) = (2, "nya check: not supported yet: P3\n");
    for (operator, expected) in
        [("==", (0, "")), ("!=", (0, "")), ("<", WAITS), ("<=", WAITS), (">", WAITS), (">=", WAITS)]
    {
        for (left, right) in [("String", "String"), ("*String", "String"), ("*mut String", "*String")] {
            let source = format!(
                "scope main;\n\nconst f := fn(a: {left}, b: {right}) -> b8 {{\n    return a {operator} b;\n}};\n"
            );
            let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, errors.as_str()), expected, "{left} {operator} {right}");
        }
    }
    let sum = "scope main;\n\nconst f := fn(a: String, b: String) -> String {\n    return a + b;\n};\n";
    assert_eq!(check_alone(sum), expected(&[("N0015", 4)]), "no operator joins two strings, R-112");
}

/// The 1-based line of the first line of `source` holding `needle`.
fn text_line_of(source: &[u8], needle: &str) -> u64 {
    let source = std::str::from_utf8(source).expect("a test source is UTF-8");
    let index =
        source.lines().position(|line| line.contains(needle)).unwrap_or_else(|| panic!("`{needle}` is in the source"));
    u64::try_from(index + 1).expect("a line number fits")
}

/// `source` checks with no diagnostic.
fn assert_text_checks(platform: &Platform, source: &[u8], what: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// `source` fails the check with exactly one error, on the line holding `needle`; the error is returned.
fn assert_text_error_on(platform: &Platform, source: &[u8], needle: &str, what: &str) -> serde_json::Value {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{what}: {diagnostics:?}");
    let line = text_line_of(source, needle);
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line), "{what}: the error is on line {line}");
    diagnostics[0].clone()
}

#[test]
fn r100_character_literal_is_an_untyped_scalar_value_defaulting_to_char() {
    const TAKES_ITS_PLACE: &[u8] = br"scope main;

const LETTER := 'a';

const characters := fn() -> u32 {
    let letter := 'a';
    let named: char = letter;
    let from_constant: char = LETTER;
    let byte: u8 = 'a';
    let wide: u32 = '\u{1F600}';
    let control: char = '\x7F';
    let emoji: char = '\u{1F600}';
    let single_quote: char = '\'';
    let newline: char = '\n';
    let next: u32 = 'a' + 1;
    let span: u8 = 'z' - 'a';
    return wide + next + u32.(span) + u32.(byte);
};
";
    const TWO_SCALARS: &[u8] = br"scope main;

const pair := fn() -> char {
    return 'ab';
};
";
    const ESCAPE_PAST_ASCII: &[u8] = br"scope main;

const high := fn() -> char {
    return '\x80';
};
";
    const SURROGATE: &[u8] = br"scope main;

const half := fn() -> char {
    return '\u{D800}';
};
";
    const PAST_THE_LAST_SCALAR: &[u8] = br"scope main;

const beyond := fn() -> char {
    return '\u{110000}';
};
";
    const PAST_THE_RANGE: &[u8] = br"scope main;

const narrow := fn() -> u16 {
    let c: u16 = '\u{1F600}';
    return c;
};
";
    const NOT_ASCII_INTO_U8: &[u8] = br"scope main;

const byte := fn() -> u8 {
    let c: u8 = '\u{E9}';
    return c;
};
";
    const INTEGER_INTO_CHAR: &[u8] = br"scope main;

const letter := fn() -> char {
    let c: char = 65;
    return c;
};
";
    const CONSTANT_ARITHMETIC_GIVES_AN_INTEGER: &[u8] = br"scope main;

const LETTER := 'a';

const next := fn() -> char {
    let n: char = LETTER + 1;
    return n;
};
";
    const CHARACTER_INTO_FLOAT: &[u8] = br"scope main;

const scale := fn() -> f32 {
    let f: f32 = 'a';
    return f;
};
";
    const ARITHMETIC_GIVES_AN_INTEGER: &[u8] = br"scope main;

const next := fn() -> char {
    let c: char = 'a' + 1;
    return c;
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        TAKES_ITS_PLACE,
        "a character literal takes `char`, `u8` or `u32` and folds as an integer",
    );
    assert_text_error_on(&platform, TWO_SCALARS, "'ab'", "`'ab'`, two scalar values in one character literal");
    assert_text_error_on(&platform, ESCAPE_PAST_ASCII, "'\\x80'", "`'\\x80'`, a `\\x` escape past `\\x7F`");
    assert_text_error_on(&platform, SURROGATE, "'\\u{D800}'", "`'\\u{D800}'`, a surrogate and no scalar value");
    assert_text_error_on(&platform, PAST_THE_LAST_SCALAR, "'\\u{110000}'", "`'\\u{110000}'`, past U+10FFFF");
    let range = assert_text_error_on(&platform, PAST_THE_RANGE, "let c: u16", "U+1F600 into `u16`");
    let message = range["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("65535"), "the error names the range of `u16`: {message}");
    assert_text_error_on(&platform, NOT_ASCII_INTO_U8, "let c: u8", "a character past ASCII into `u8`");
    let integer = assert_text_error_on(&platform, INTEGER_INTO_CHAR, "let c: char", "`65` into `char`");
    let fixed = text_certain_edits_applied(INTEGER_INTO_CHAR, &integer);
    assert!(fixed.contains("let c: char = 'A';"), "the certain help writes `'A'`: {fixed}");
    let float = assert_text_error_on(&platform, CHARACTER_INTO_FLOAT, "let f: f32", "`'a'` into `f32`");
    let fixed = text_certain_edits_applied(CHARACTER_INTO_FLOAT, &float);
    assert!(fixed.contains("let f: f32 = 97.0;"), "the certain help writes `97.0`: {fixed}");
    assert_text_error_on(
        &platform,
        ARITHMETIC_GIVES_AN_INTEGER,
        "let c: char",
        "`'a' + 1`, an untyped integer, into `char`",
    );
    assert_text_error_on(
        &platform,
        CONSTANT_ARITHMETIC_GIVES_AN_INTEGER,
        "let n: char",
        "`LETTER + 1`, an integer, into `char`, though `LETTER` alone is a `char`",
    );
}

#[test]
fn r107_string_slices_by_byte_range_and_has_no_integer_index() {
    const BYTE_RANGE: &[u8] = r#"scope main;

const FIRST_TWO: String = "héllo"[0..3];

const rest := fn(line: String) -> String {
    return line[1..3];
};

const byte := fn(line: String) -> u8 {
    return line.bytes()[2];
};
"#
    .as_bytes();
    const INTEGER_INDEX: &[u8] = br"scope main;

const byte := fn(line: String) -> u8 {
    return line[2];
};
";
    const OFF_A_BOUNDARY: &[u8] = r#"scope main;

const CUT: String = "héllo"[0..2];
"#
    .as_bytes();
    const BYTES_ARE_NO_STRING: &[u8] = br"scope main;

const view := fn(line: String) -> String {
    let made: String = line.bytes();
    return made;
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, BYTE_RANGE, "a `String` slices by byte range and reads a byte through `bytes()`");
    let index = assert_text_error_on(&platform, INTEGER_INDEX, "return line[2];", "`line[2]`, an integer index");
    let fixed = text_certain_edits_applied(INTEGER_INDEX, &index);
    assert!(fixed.contains("return line.bytes()[2];"), "the fix writes `line.bytes()[2]`: {fixed}");
    let boundary = assert_text_error_on(&platform, OFF_A_BOUNDARY, "const CUT", "a constant slice inside `é`");
    let message = boundary["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("bounds"), "the compile time trap names its kind `bounds`: {message}");
    assert_text_error_on(&platform, BYTES_ARE_NO_STRING, "let made", "a `Slice(*u8)` where a `String` is wanted");
}

#[test]
fn r108_char_compares_converts_and_has_no_arithmetic() {
    const COMPARES_AND_CONVERTS: &[u8] = br"scope main;

const classify := fn(c: char) -> u32 {
    let mut found: u32 = 0;
    if c == 'x' {
        found = 1;
    }
    if c < 'b' {
        found = 2;
    }
    let checked: ?char = char.from(c.value());
    let letters: RangeInclusive(char) = 'a'..='z';
    return found + c.value();
};
";
    const NO_ARITHMETIC: &[u8] = br"scope main;

const next := fn(c: char) -> char {
    return c + 1;
};
";
    const NO_HALF_OPEN_RANGE: &[u8] = br"scope main;

const letters := fn(first: char, last: char) {
    for letter in first..last {}
};
";
    const VALUE_IS_U32: &[u8] = br"scope main;

const narrow := fn(c: char) -> u8 {
    return c.value();
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        COMPARES_AND_CONVERTS,
        "`char` compares, converts through `value` and `char.from` and builds a `RangeInclusive(char)`",
    );
    assert_text_error_on(&platform, NO_ARITHMETIC, "return c + 1;", "`+` over a `char`");
    assert_text_error_on(&platform, NO_HALF_OPEN_RANGE, "first..last", "`..` over `char`, which attaches none");
    assert_text_error_on(&platform, VALUE_IS_U32, "return c.value();", "`char.value()`, a `u32`, as a `u8`");
}

#[test]
fn r109_string_walks_as_chars_and_its_bytes_as_a_u8_slice() {
    const WALKS: &[u8] = br"scope main;

const count := fn(line: String) -> u64 {
    let mut total: u64 = 0;
    for character in line {
        let scalar: char = character;
        total += 1;
    }
    let bytes: Slice(*u8) = line.bytes();
    for byte in line.bytes() {
        let value: u8 = byte;
        total += u64.(value);
    }
    return total;
};
";
    const CHARACTER_IS_NO_BYTE: &[u8] = br"scope main;

const count := fn(line: String) {
    for character in line {
        let byte: u8 = character;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, WALKS, "`for` over a `String` binds `char`s, over `bytes()` `u8`s");
    assert_text_error_on(&platform, CHARACTER_IS_NO_BYTE, "let byte: u8", "a `String` walk's `char` as a `u8`");
}

/// Held unlisted until TODO.md's question on R-110's hash at P3 is answered: `hash` takes R-226's `hash.Hasher`, P6.
#[test]
fn r108_char_attaches_hash() {
    const HASH: &[u8] = b"scope main;\n\nconst CHAR_HASH := char.hash;\n";
    const NO_HASH: &[u8] = b"scope main;\n\nconst CHAR_HASH := char.hash;\n\nconst FLOAT_HASH := f64.hash;\n";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, HASH, "`char` attaches `Hashable`'s `hash`");
    assert_text_error_on(&platform, NO_HASH, "f64.hash", "`hash` of a float, which attaches none, beside `char`'s");
}

/// Held unlisted until TODO.md's question on R-110's hash at P3 is answered: `hash` takes R-226's `hash.Hasher`, P6.
#[test]
fn r110_string_attaches_hash() {
    const HASH: &[u8] = b"scope main;\n\nconst STRING_HASH := String.hash;\n";
    const NO_HASH: &[u8] = b"scope main;\n\nconst STRING_HASH := String.hash;\n\nconst FLOAT_HASH := f64.hash;\n";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, HASH, "`String` attaches `Hashable`'s `hash`");
    assert_text_error_on(&platform, NO_HASH, "f64.hash", "`hash` of a float, which attaches none, beside `String`'s");
}

#[test]
fn r110_equality_over_strings_pointers_and_floats_and_none_over_slices() {
    const EQUATABLE: &[u8] = br#"scope main;

const meta := scope "std/meta";

const Meters := distinct u32;

const orders := fn(left: Order, right: Order) -> b8 {
    return left == right and left != .greater;
};

const absent := fn(maybe: ?*u32) -> b8 {
    let mut empty: b8 = false;
    switch maybe {
        case .none: {
            empty = true;
        };
        case .some(_): {};
    }
    return empty;
};

const same_text := fn(left: String, right: String) -> b8 {
    return left == right and left != "other";
};

const ordered := fn(left: String, right: String) -> b8 {
    return left.compare(&right) == .less;
};

const pointees := fn(left: *u32, right: *u32) -> b8 {
    return left == right and not meta.same(left, right);
};

const lengths := fn(left: Meters, right: Meters) -> b8 {
    return left == right;
};

const vectors := fn(left: f32x3, right: f32x3) -> b8 {
    return left == right;
};

const floats := fn(left: f64, right: f64) -> b8 {
    return left == right or left < right;
};
"#;
    const SLICES: &[u8] = br"scope main;

const same := fn(left: Slice(*u8), right: Slice(*u8)) -> b8 {
    return left == right;
};
";
    const OPTIONAL_POINTER: &[u8] = br"scope main;

const absent := fn(maybe: ?*u32) -> b8 {
    return maybe == .none;
};
";
    const FLOAT_COMPARE: &[u8] = br"scope main;

const ordered := fn(left: f64, right: f64) -> b8 {
    return left.compare(&right) == .less;
};
";
    const FLOAT_HASH: &[u8] = br"scope main;

const FLOAT_HASH := f64.hash;
";
    const FLOAT_PART: &[u8] = br"scope main;

const Sample := struct {
    value: f64;
};

const same := fn(left: Sample, right: Sample) -> b8 {
    return left == right;
};
";
    const POINTER_PART: &[u8] = br"scope main;

const Link := struct {
    next: *u32;
};

const same := fn(left: Link, right: Link) -> b8 {
    return left == right;
};
";
    const POINTER_PART_OWN_EQUALITY: &[u8] = br#"scope main;

const meta := scope "std/meta";

const Link := struct {
    next: *u32;
};

const Link.(_ == _) := fn(left: Link, right: Link) -> b8 {
    return meta.same(left.next, right.next);
};

const same := fn(left: Link, right: Link) -> b8 {
    return left == right;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        EQUATABLE,
        "`==` over `String`s, enums, pointees, distinct types, vectors and floats, `compare`, `meta.same` and a \
         `?*T` tested by pattern",
    );
    assert_text_error_on(&platform, SLICES, "return left == right;", "`==` over slices, which are `@not(Equatable)`");
    assert_text_error_on(&platform, OPTIONAL_POINTER, "maybe == .none", "`==` over a `?*T`, tested by pattern");
    assert_text_error_on(&platform, FLOAT_COMPARE, "left.compare", "`compare` over a float, which attaches none");
    assert_text_error_on(&platform, FLOAT_HASH, "f64.hash", "`hash` of a float, which attaches none");
    assert_text_error_on(&platform, FLOAT_PART, "return left == right;", "`==` over a struct with a float part");
    assert_text_error_on(&platform, POINTER_PART, "return left == right;", "`==` over a struct with a pointer part");
    assert_text_checks(
        &platform,
        POINTER_PART_OWN_EQUALITY,
        "a struct with a pointer part compares through the `(_ == _)` its scope attaches",
    );
}

#[test]
fn r111_switch_over_string_takes_literal_cases_and_a_catch_all() {
    const LITERAL_CASES: &[u8] = br#"scope main;

const rank := fn(word: String) -> u32 {
    let mut found: u32 = 0;
    switch word {
        case "alpha": {
            found = 1;
        };
        case "beta": {
            found = 2;
        };
        case _: {};
    }
    return found;
};
"#;
    const INTEGER_CASE: &[u8] = br#"scope main;

const rank := fn(word: String) -> u32 {
    let mut found: u32 = 0;
    switch word {
        case 1: {
            found = 1;
        };
        case _: {};
    }
    return found;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, LITERAL_CASES, "a `switch` over a `String` with literal cases and `case _`");
    assert_text_error_on(&platform, INTEGER_CASE, "case 1", "an integer case in a `switch` over a `String`");
}

#[test]
fn r112_strings_have_no_concatenation_operator_and_join_into_an_arena() {
    const JOINS: &[u8] = br#"scope main;

const arena := scope "std/arena";
const text := scope "std/text";

const whole := fn(memory: *mut arena.Arena, parts: Slice(*String)) -> String {
    let mut line: String = "out of memory";
    switch text.join(memory, parts) {
        case .value(joined): {
            line = joined;
        };
        case .error(_): {};
    }
    return line;
};
"#;
    const CONCATENATES: &[u8] = br#"scope main;

const whole := fn(left: String, right: String) -> String {
    return left + right;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, JOINS, "`text.join(memory, parts)` gives a `String`, failing as an arena push does");
    assert_text_error_on(&platform, CONCATENATES, "return left + right;", "`+` over two `String`s");
}

#[test]
fn an_import_path_literal_reads_as_any_string_literal() {
    let doc = "scope doc;\n\npub const LIMIT := 2;\n";
    let main = |path: &str, member: &str| {
        format!(
            "scope main;\n\nconst doc := scope \"{path}\";\n\nconst b := fn() -> u32 {{\n    return doc.{member};\n}};\n"
        )
    };
    assert_eq!(check_beside(doc, &main("d\\u{6f}c", "GONE")), expected(&[("N0008", 6)]), "the escape names doc.nl");
    assert_eq!(check_beside(doc, &main("d\\qoc", "LIMIT")), expected(&[("N0010", 3)]), "a bad escape is one error");
    assert_eq!(check_beside(doc, &main("d\\0oc", "LIMIT")), expected(&[("N0007", 3)]), "a zero byte names no file");
    for (escape, shown) in [("\\n", '\u{240a}'), ("\\u{1b}", '\u{241b}'), ("\\0", '\u{2400}')] {
        let source = main(&format!("a{escape}b"), "LIMIT");
        assert_eq!(check_beside(doc, &source), expected(&[("N0007", 3)]));
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        cli::run(&["check", SOURCE_PATH, "-format", "short"].map(str::to_owned), &platform);
        let output = String::from_utf8_lossy(&console.output()).into_owned();
        assert!(!output.contains(|c: char| c.is_control() && c != '\n'), "{output:?} writes a control character raw");
        assert!(output.contains(&format!("`a{shown}b`")), "{output:?} shows the path");
    }
}
