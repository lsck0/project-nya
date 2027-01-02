//! Characters and strings, R-100 and R-106 to R-111, alike in a built program and in what the compiler evaluates.

use super::scalars::truths_run;
use super::{assert_traps, database_for, program_module, source_run};
use backend::ir::module_verify;
use harness::target::Target;

const CHARACTERS: &str = r#"const NOT_ONE: u32 = 0xFFFFFFFF;

/// The scalar value `char.from` gives back, or `NOT_ONE`.
const checked := fn(value: u32) -> u32 {
    return switch char.from(value) {
        case .some(character): character.value();
        case .none: NOT_ONE;
    };
};

const same := fn(character: char) -> char { return character; };

/// How many characters a run has, and their scalar values' sum.
const counted := fn(first: char, last: char) -> u32 {
    let mut count: u32 = 0;
    for found in first..=last { count += 1; }
    return count;
};
const summed := fn(first: char, last: char) -> u32 {
    let mut sum: u32 = 0;
    for found in first..=last { sum += found.value(); }
    return sum;
};

/// How many characters a text has, their scalar values' sum, and its bytes' sum.
const text_count := fn(text: String) -> u32 {
    let mut count: u32 = 0;
    for character in text { count += 1; }
    return count;
};
const text_sum := fn(text: String) -> u32 {
    let mut sum: u32 = 0;
    for character in text { sum += character.value(); }
    return sum;
};
const byte_sum := fn(text: String) -> u32 {
    let mut sum: u32 = 0;
    for byte in text.bytes() { sum += u32.(byte); }
    return sum;
};

/// A character in a branch, as the type that the value beside it or its place has.
const letter_chosen := fn(is_first: b8) -> char { return same(if is_first { 'a' } else { '\u{1F600}' }); };
const byte_chosen := fn(is_first: b8, byte: u8) -> u8 {
    let chosen := if is_first { 'a' } else { byte };
    return chosen;
};
const is_chosen := fn(is_first: b8, character: char) -> b8 {
    return character == (if is_first { 'a' } else { 'b' });
};

/// A character beside a number of a branch, as its scalar value.
const added := fn(is_first: b8) -> u8 { return 'a' + (if is_first { 1 } else { 2 }); };
const is_number_chosen := fn(is_first: b8) -> b8 { return 'a' == (if is_first { 97 } else { 2 }); };

const EVALUATED_TEXT: u32 = text_sum("a\u{1F600}");
const EVALUATED_COUNT: u32 = counted('\u{D7FE}', '\u{E001}');
const EVALUATED_SCALAR: u32 = checked(0x10FFFF);
const EVALUATED_SURROGATE: u32 = checked(0xD800);
const EVALUATED_CHOICE: u32 = letter_chosen(false).value();

"#;

/// R-108, R-100: `char.from` takes every scalar value and nothing else, while the program runs and while it compiles,
/// and a literal passes through a call as the character it writes.
#[test]
fn characters_hold_scalar_values_alone_at_every_edge() {
    let mut truths = vec![
        "EVALUATED_SCALAR == 0x10FFFF".to_owned(),
        "EVALUATED_SURROGATE == NOT_ONE".to_owned(),
        "EVALUATED_COUNT == 4".to_owned(),
        "EVALUATED_CHOICE == 0x1F600".to_owned(),
        "counted('a', 'z') == 26 and counted('z', 'a') == 0 and counted('a', 'a') == 1".to_owned(),
        r"summed('\u{D7FF}', '\u{E000}') == 0xD7FF + 0xE000".to_owned(),
        r"counted('\u{10FFFE}', '\u{10FFFF}') == 2 and counted('\0', '\u{FF}') == 256".to_owned(),
        "same('a').value() == 97".to_owned(),
        "letter_chosen(true) == 'a' and letter_chosen(false).value() == 0x1F600".to_owned(),
        "byte_chosen(true, 7) == 97 and byte_chosen(false, 7) == 7".to_owned(),
        "added(true) == 98 and added(false) == 99".to_owned(),
        "is_number_chosen(true) and not is_number_chosen(false)".to_owned(),
        "is_chosen(true, 'a') and not is_chosen(false, 'a') and is_chosen(false, 'b')".to_owned(),
        r"same('\'').value() == 39".to_owned(),
        r"same('\u{1F600}').value() == 0x1F600".to_owned(),
        "same('a') == 'a'".to_owned(),
        "same('a') != 'b'".to_owned(),
        r"same('z') < '\u{E9}'".to_owned(),
        r"same('\u{10FFFF}') > '\u{FFFF}'".to_owned(),
        "same('a') <= 'a' and same('a') >= 'a'".to_owned(),
    ];
    for value in [0, 0x7F, 0x80, 0xD7FF, 0xD800, 0xDFFF, 0xE000, 0xFFFF, 0x1_0000, 0x10_FFFF, 0x11_0000, u32::MAX] {
        let expected = char::from_u32(value).map_or(u32::MAX, u32::from);
        truths.push(format!("checked({value}) == {expected}"));
    }
    assert_eq!(truths_run("character_edges", CHARACTERS, &truths), Vec::<String>::new());
}

/// R-109, R-107: a text gives its characters at both ends of each width UTF-8 has, and its bytes, while the program runs
/// and while it compiles.
#[test]
fn a_text_walks_as_its_characters_and_its_bytes() {
    let mut truths = vec![
        "EVALUATED_TEXT == 97 + 0x1F600".to_owned(),
        r#"text_count("") == 0 and byte_sum("") == 0"#.to_owned(),
        r#"text_count("h\u{E9}llo") == 5 and "h\u{E9}llo".bytes().count == 6"#.to_owned(),
        r#"text_count("a\0b") == 3"#.to_owned(),
    ];
    for scalar in [0, 0x7F, 0x80, 0x7FF, 0x800, 0xD7FF, 0xE000, 0xFFFF, 0x1_0000, 0x3_FFFF, 0x10_FFFF] {
        let character = char::from_u32(scalar).expect("each is a scalar value");
        let bytes: u32 = character.to_string().bytes().map(u32::from).sum();
        // Between two others, so that a wrong width reads a wrong neighbour.
        let text = format!(r#""a\u{{{scalar:X}}}z""#);
        truths.push(format!("text_count({text}) == 3 and text_sum({text}) == {}", 97 + scalar + 122));
        truths.push(format!("byte_sum({text}) == {}", 97 + bytes + 122));
    }
    assert_eq!(truths_run("text_walk", CHARACTERS, &truths), Vec::<String>::new());
}

const STRING_SWITCHES: &str = r#"const word_rank := fn(word: String) -> u64 {
    return switch word {
        case "": 1;
        case "one", "ONE": 2;
        case "\u{E9}": 3;
        case "onetwo" if word.count > 6: 4;
        case "three" if word.count == 5: 5;
        case whole @ "whole": whole.count + 100;
        case other if other.count == 4: 6;
        case other: other.count + 1000;
    };
};

const pointed_rank := fn(word: *String) -> u64 {
    return switch word { case "one": 1; case _: 0; };
};

const local_rank := fn(word: String) -> u64 { return pointed_rank(&word); };

const only_other := fn(word: String) -> u64 {
    return switch word { case other: other.count; };
};

"#;

/// R-111: each case is found by its bytes, a guard that fails goes on to the next arm, and a name binds the text.
#[test]
fn a_string_switch_finds_the_case_of_the_bytes() {
    let mut truths = Vec::new();
    let mut constants = String::new();
    for (index, (word, rank)) in [
        ("\"\"", 1),
        ("\"one\"", 2),
        ("\"ONE\"", 2),
        ("\"xoney\"[1..4]", 2),
        ("\"\\u{E9}\"", 3),
        ("\"e\\u{301}\"", 1003),
        ("\"onetwo\"", 1006),
        ("\"three\"", 5),
        ("\"whole\"", 105),
        ("\"four\"", 6),
        ("\"on\"", 1002),
        ("\"a text longer than every case\"", 1029),
    ]
    .into_iter()
    .enumerate()
    {
        truths.push(format!("word_rank({word}) == {rank}"));
        constants.push_str(&format!("const EVALUATED_{index}: u64 = word_rank({word});\n"));
        truths.push(format!("EVALUATED_{index} == {rank}"));
    }
    truths.push("local_rank(\"one\") == 1 and local_rank(\"two\") == 0".to_owned());
    truths.push("only_other(\"abc\") == 3".to_owned());
    let functions = format!("{STRING_SWITCHES}{constants}\n");
    assert_eq!(truths_run("string_switches", &functions, &truths), Vec::<String>::new());
}

/// R-111: as many cases as a generated table has, each found and no text beside them.
#[test]
fn a_string_switch_of_many_cases_finds_each() {
    const CASE_COUNT: u32 = 300;
    let cases: String = (0..CASE_COUNT).map(|index| format!("        case \"key_{index}\": {index};\n")).collect();
    let functions = format!(
        "const key_index := fn(key: String) -> u32 {{\n    return switch key {{\n{cases}        case _: {CASE_COUNT};\n    \
         }};\n}};\n\n"
    );
    let truths: Vec<String> = (0..=CASE_COUNT).map(|index| format!("key_index(\"key_{index}\") == {index}")).collect();
    assert_eq!(truths_run("string_switch_many_cases", &functions, &truths), Vec::<String>::new());
}

/// R-061, R-111: a `switch` over a string whose arms wait for a type gives the value that one over an integer gives, in
/// a built program and while it compiles.
#[test]
fn a_string_switch_of_literals_gives_what_one_over_an_integer_gives() {
    // What a function returns with `{}` for the `switch`, its type, and the values of the two arms and the results.
    let forms = [
        ("{}", "s32", ["2", "3"], ["2", "3"]),
        ("{}", "f64", ["2.5", "1"], ["2.5", "1.0"]),
        ("{}", "b8", ["true", "false"], ["true", "false"]),
        ("{}", "char", ["'q'", "'r'"], ["'q'", "'r'"]),
        ("{}", "String", ["\"q\"", "\"other\""], ["\"q\"", "\"other\""]),
        ("1 + {}", "s32", ["2", "3"], ["3", "4"]),
        ("byte + {}", "u8", ["2", "3"], ["7", "8"]),
        ("cells[{}]", "u8", ["2", "3"], ["30", "40"]),
        ("same({})", "s32", ["2", "3"], ["2", "3"]),
        ("both(byte, {})", "u8", ["2", "3"], ["2", "3"]),
        ("chosen({})", "u8", ["2", "3"], ["12", "13"]),
        ("({}, 'q').0", "s32", ["2", "3"], ["2", "3"]),
        ("if byte == 5 { {} } else { 9 }", "s32", ["2", "3"], ["2", "3"]),
        ("{}", "s32", ["2", "{ return 9; }"], ["2", "9"]),
        ("summed(0 ..= {})", "s32", ["2", "3"], ["3", "6"]),
    ];
    let mut functions = "const same := fn(value: $T) -> T { return value; };
const both := fn(left: $T, right: T) -> T { return right; };
const chosen := fn(value: u8) -> u8 { return value + 10; };
const chosen := fn(value: String) -> u8 { return 0; };
const summed := fn(range: RangeInclusive(s32)) -> s32 {
    let mut sum: s32 = 0;
    for value in range { sum += value; }
    return sum;
};
"
    .to_owned();
    let mut truths = Vec::new();
    for (index, (form, result, [first, other], expected)) in forms.into_iter().enumerate() {
        for (kind, parameter, case, given) in
            [("string", "String", "\"x\"", ["\"x\"", "\"xy\""]), ("integer", "u64", "1", ["1", "2"])]
        {
            let switch = format!("switch key {{ case {case}: {first}; case _: {other}; }}");
            let name = format!("{kind}_{index}");
            functions.push_str(&format!(
                "const {name} := fn(key: {parameter}, byte: u8, cells: u8[4]) -> {result} {{\n    \
                 let held := {};\n    return held;\n}};\n",
                form.replace("{}", &switch)
            ));
            for (at, (key, value)) in given.into_iter().zip(expected).enumerate() {
                let call = format!("{name}({key}, 5, .{{ 10, 20, 30, 40 }})");
                functions.push_str(&format!("const EVALUATED_{kind}_{index}_{at}: {result} = {call};\n"));
                truths.push(format!("{call} == {value}"));
                truths.push(format!("EVALUATED_{kind}_{index}_{at} == {value}"));
            }
        }
    }
    functions.push_str("const HELD := switch \"x\" { case \"x\": 2; case _: 0; };\n\n");
    truths.push("HELD == 2".to_owned());
    assert_eq!(truths_run("string_switches_of_literals", &functions, &truths), Vec::<String>::new());
}

/// R-106: a `\\` that ends its line joins it with the next, whose indentation goes with it.
#[test]
fn a_backslash_at_the_end_of_a_line_joins_it_with_the_next() {
    for (name, line_end) in [("string_lines_joined", "\n"), ("string_lines_joined_crlf", "\r\n")] {
        let functions = format!(
            "const JOINED := \"one \\{line_end}    \ttwo\";\nconst joined := fn() -> String {{\n    return \"one \\{line_end}  two\";\n}};\n\
             const BROKEN := \"one{line_end}  two\";\n\n"
        );
        let truths =
            ["JOINED == \"one two\"", "joined() == \"one two\"", "BROKEN == \"one\\n  two\""].map(str::to_owned);
        assert_eq!(truths_run(name, &functions, &truths), Vec::<String>::new());
    }
}

const NICHES: &str = r#"@niche(0xFFFF) const Slot := distinct u16;
@niche(0) const Key := struct { index: u32; generation: u32; };

const slot_or := fn(slot: ?Slot, otherwise: u16) -> u16 {
    return switch slot { case .some(found): u16.(found); case .none: otherwise; };
};
const slot_find := fn(number: u16) -> ?Slot {
    if number > 9 { return .none; }
    return Slot.(number);
};
const key_generation := fn(key: ?Key) -> u32 {
    return switch key { case .some(found): found.generation; case .none: 0; };
};
const letter_or := fn(letter: ?char, otherwise: char) -> char {
    return switch letter { case .some(found): found; case .none: otherwise; };
};

const EVALUATED_SOME: u16 = slot_or(slot_find(0), 77);
const EVALUATED_NONE: u16 = slot_or(slot_find(10), 77);
const HELD: ?char = 'x';
const EMPTY: ?char = .none;

"#;

/// R-330: an option over a type with a niche tells `none` from every value, in a register, in memory and in a constant.
#[test]
fn an_option_over_a_niche_tells_none_from_every_value() {
    let truths = [
        "slot_or(slot_find(0), 77) == 0 and slot_or(slot_find(10), 77) == 77",
        "slot_or(.some(Slot.(0xFFFE)), 77) == 0xFFFE",
        "EVALUATED_SOME == 0 and EVALUATED_NONE == 77",
        "letter_or('\\u{10FFFF}', 'n') == '\\u{10FFFF}' and letter_or(.none, 'n') == 'n'",
        "key_generation(Key.{ index = 1, generation = 5 }) == 5 and key_generation(.none) == 0",
        "letter_or(HELD, 'n') == 'x' and letter_or(EMPTY, 'n') == 'n'",
    ]
    .map(str::to_owned);
    assert_eq!(truths_run("option_niches", NICHES, &truths), Vec::<String>::new());
}

const NICHE_WRITES: &str = "@niche(0) const Slot := distinct u32;\n\
    @niche(0) const Key := struct { index: u32; generation: u32; };\nconst Holder := struct { key: Key; };\n\
    @c_import const strlen: fn(bytes: *u8) -> u64;\n\
    const low := fn(value: u64) -> u32 { return switch value { case 0: 0; case _: 1; }; };\n\
    const key_make := fn() -> Key { return .{ index = 1, generation = 2 }; };\n";

/// R-330: a write to the field that holds the niche builds a value of the type, so it traps with `tag` as a literal of
/// the struct does; any other write to it holds.
#[test]
fn a_write_of_the_niche_to_its_field_traps_with_tag() {
    for (name, body, site) in [
        ("plain", "let mut key := key_make(); key.index = low(strlen(\"\"));", "= low(strlen"),
        ("compound", "let mut key := key_make(); key.index -= low(strlen(\"a\"));", "-= low"),
        ("pointer", "let mut key := key_make(); let held := &mut key; held.index = low(strlen(\"\"));", "= low(strlen"),
        (
            "nested",
            "let mut holder := Holder.{ key = key_make() }; holder.key.index = low(strlen(\"\"));",
            "= low(strlen",
        ),
        ("distinct", "let mut slot := Slot.(low(strlen(\"a\"))); slot -= Slot.(low(strlen(\"a\")));", "-= Slot"),
    ] {
        let source = format!("scope main;\n\n{NICHE_WRITES}const main := fn() {{\n    {body}\n}};\n");
        let run = source_run(&format!("niche_write_{name}"), source.as_bytes());
        assert_traps(&run, source.as_bytes(), "tag", site, site);
    }
    let truths = ["written(7) == 7", "WRITTEN == 9"].map(str::to_owned);
    let functions = format!(
        "{NICHE_WRITES}const written := fn(index: u32) -> u32 {{\n    let mut key := key_make();\n    key.index = index;\n    \
         let held: ?Key = key;\n    return switch held {{ case .some(found): found.index; case .none: 0; }};\n}};\n\
         const WRITTEN: u32 = written(9);\n"
    );
    assert_eq!(truths_run("niche_writes", &functions, &truths), Vec::<String>::new());
}

const COUNTED: &str = r#"scope main;

const kind := fn(text: String) -> u32 {
    return switch text { case "code": 1; case "index": 2; case _: 3; };
};
const is_same := fn(left: String, right: String) -> b8 { return left == right; };
const part := fn(text: String, start: u64, end: u64) -> String { return text[start .. end]; };
const bytes := fn(text: String) -> Slice(*u8) { return text.bytes(); };
const sum := fn(text: String) -> u32 {
    let mut total: u32 = 0;
    for character in text { total += character.value(); }
    return total;
};
const after := fn(character: char) -> ?char { return char.from(character.value() + 1); };

const KIND: u64 = kind(part("an index", 3, 8));
const SUM: u64 = sum("\u{E9}a");
const SAME: u64 = if is_same("code", "code") and not is_same("code", "cod") { 5 } else { 4 };

// Each checks only where the constant has the value written out.
const kind_known := fn(cells: u8[KIND]) -> u8[2] { return cells; };
const sum_known := fn(cells: u8[SUM]) -> u8[330] { return cells; };
const same_known := fn(cells: u8[SAME]) -> u8[5] { return cells; };

const main := fn() {};
"#;

/// R-012, R-107: what reads a text holds its count in the bits of the target's pointers, while the program compiles and
/// in the code of a built one.
#[test]
fn texts_lower_and_evaluate_with_the_count_of_their_target() {
    for name in ["riscv32-none", "x86_64-linux"] {
        let target = Target::find(name).expect("a target of the table");
        let module = program_module(&database_for(COUNTED.as_bytes(), target), "lower_texts");
        assert_eq!(module_verify(&module), Ok(()), "{name}");
    }
}
