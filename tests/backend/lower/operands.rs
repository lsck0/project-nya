//! A template's eager operand, R-268: each kind of operand in each kind of use, beside the same code written by hand.

use std::fmt::Write as _;

use super::program_run;

/// An operand as a use writes it, and what stands for its name in the code written by hand: a `let` that runs what of
/// the operand runs, and the expression each `$name` is.
struct Operand {
    written: &'static str,
    held: &'static str,
    name: &'static str,
    /// Whether the operand is a place that may be written.
    is_writable: bool,
}

const fn place(written: &'static str, held: &'static str) -> Operand {
    Operand { written, held, name: "*held", is_writable: true }
}

const fn value(written: &'static str, held: &'static str) -> Operand {
    Operand { written, held, name: "held", is_writable: false }
}

/// Operands of a parameter of type `u64`.
const NUMBERS: &[Operand] = &[
    value("7", "let held: u64 = 7;"),
    value("next(&mut calls)", "let held := next(&mut calls);"),
    value("made(&mut calls).y", "let held := made(&mut calls).y;"),
    Operand { written: "SEVEN", held: "", name: "SEVEN", is_writable: false },
    Operand { written: "(SEVEN)", held: "", name: "SEVEN", is_writable: false },
    place("number", "let held := &mut number;"),
    place("*pointer", "let held := pointer;"),
    place("pointer", "let held := pointer;"),
    place("*given(&mut calls, pointer)", "let held := given(&mut calls, pointer);"),
    place("point.x", "let held := &mut point.x;"),
    place("line.to.y", "let held := &mut line.to.y;"),
    place("to_line.to.y", "let held := &mut to_line.to.y;"),
    place("found(&mut calls, to_line).to.x", "let held := &mut found(&mut calls, to_line).to.x;"),
    place("chain.line.from.x", "let held := &mut chain.line.from.x;"),
];

/// Operands of a parameter of type `Point`.
const POINTS: &[Operand] = &[
    value("made(&mut calls)", "let held := made(&mut calls);"),
    place("point", "let held := &mut point;"),
    place("to_point", "let held := to_point;"),
    place("*to_point", "let held := to_point;"),
    place("line.to", "let held := &mut line.to;"),
    place("to_line.from", "let held := &mut to_line.from;"),
    place("found(&mut calls, to_line).to", "let held := &mut found(&mut calls, to_line).to;"),
];

/// Operands of a parameter of type `*u64`.
const POINTERS: &[Operand] = &[
    value("pointer", "let held: *u64 = pointer;"),
    value("&number", "let held: *u64 = &number;"),
    value("&line.to.x", "let held: *u64 = &line.to.x;"),
    value("given(&mut calls, pointer)", "let held: *u64 = given(&mut calls, pointer);"),
];

/// What a template does with its operand `$a`.
struct Use {
    name: &'static str,
    /// The quote's text, `$on` its second operand.
    quote: &'static str,
    /// The same by hand, where it is not the quote with its names replaced: templates written out.
    by_hand: Option<&'static str>,
    /// Whether the use writes the operand.
    writes: bool,
}

const fn reads(name: &'static str, quote: &'static str) -> Use {
    Use { name, quote, by_hand: None, writes: false }
}

const fn writes(name: &'static str, quote: &'static str) -> Use {
    Use { name, quote, by_hand: None, writes: true }
}

const fn hands_on(name: &'static str, quote: &'static str, by_hand: &'static str) -> Use {
    Use { name, quote, by_hand: Some(by_hand), writes: false }
}

const NUMBER_USES: &[Use] = &[
    reads("never", "{ let mut sum: u64 = 1;\n if $on { sum = 2; }\n sum }"),
    // Without `$on` the operand is spliced in place where it runs first.
    reads("in_place", "same($a)"),
    reads("in_place_address", "read(&$a)"),
    reads("last", "{ let one: u64 = 1;\n one + $a }"),
    reads("several", "same($a) + ($a * 10)"),
    reads("in_a_branch_and_after", "{ let mut sum: u64 = 0;\n if $on { sum = $a; }\n (sum * 10) + $a }"),
    reads("in_each_branch", "{ let mut sum: u64 = 0;\n if $on { sum = $a; } else { sum = $a * 3; }\n sum }"),
    reads(
        "in_a_loop_and_after",
        "{ let mut sum: u64 = 0;\n let mut index: u64 = 0;\n while index < 3 { sum = sum + $a; index = index + 1; }\n \
         sum + $a }",
    ),
    reads("as_a_condition", "{ let mut sum: u64 = 0;\n if $a < 6 { sum = $a; }\n sum }"),
    reads("address", "{ let at := &$a;\n read(at) + $a }"),
    reads("address_in_a_branch", "{ let mut sum: u64 = 0;\n if $on { sum = read(&$a); }\n sum + read(&$a) }"),
    hands_on("handed_on", "(two $a plus $a) + $a", "(same($a) + same($a)) + $a"),
    hands_on(
        "handed_on_in_a_branch",
        "{ let mut sum: u64 = 0;\n if $on { sum = two $a plus 1; }\n sum + (two 1 plus $a) }",
        "{ let mut sum: u64 = 0;\n if $on { sum = same($a) + same(1); }\n sum + (same(1) + same($a)) }",
    ),
    hands_on("handed_on_twice", "(four $a times) + $a", "((same($a) + same($a)) + (same($a) + same($a))) + $a"),
    hands_on("handed_on_by_address", "(peek $a) + $a", "read(&$a) + $a"),
    writes("written", "{ $a = $a + 5;\n $a }"),
    writes("written_in_place", "{ $a = 9;\n 1 }"),
    writes("written_in_a_branch", "{ if $on { $a = 8; }\n $a }"),
    writes(
        "written_in_a_loop",
        "{ let mut index: u64 = 0;\n while index < 3 { $a = $a + index; index = index + 1; }\n $a }",
    ),
    writes("written_by_address", "{ raise(&mut $a);\n $a }"),
    Use {
        name: "written_by_another",
        quote: "{ let before := $a;\n put $a to 6;\n (before * 10) + $a }",
        by_hand: Some("{ let before := $a;\n $a = same(6);\n (before * 10) + $a }"),
        writes: true,
    },
];

const POINT_USES: &[Use] = &[
    reads("a_field", "same($a.y)"),
    reads("fields", "$a.x + ($a.y * 10)"),
    reads("a_field_in_a_branch_and_after", "{ let mut sum: u64 = 0;\n if $on { sum = $a.y; }\n (sum * 10) + $a.y }"),
    reads("whole_and_a_field", "{ let whole := $a;\n whole.x + $a.y }"),
    reads("a_field_s_address", "{ let mut sum: u64 = 0;\n if $on { sum = read(&$a.x); }\n sum + read(&$a.y) }"),
    hands_on("a_field_handed_on", "(two $a.x plus $a.y) + $a.x", "(same($a.x) + same($a.y)) + $a.x"),
    hands_on(
        "handed_on",
        "{ let mut sum: u64 = 0;\n if $on { sum = across $a; }\n sum + (across $a) }",
        "{ let mut sum: u64 = 0;\n if $on { sum = $a.x + ($a.y * 2); }\n sum + ($a.x + ($a.y * 2)) }",
    ),
    writes("a_field_written", "{ if $on { $a.x = 6; }\n $a.y = $a.x + 1;\n $a.x + $a.y }"),
    writes("whole_written", "{ $a = .{ x = 8, y = 9 };\n $a.x }"),
];

const POINTER_USES: &[Use] = &[
    reads("pointee", "same(*$a)"),
    reads("pointee_in_a_branch_and_after", "{ let mut sum: u64 = 0;\n if $on { sum = *$a; }\n (sum * 10) + *$a }"),
    hands_on("pointee_handed_on", "(two *$a plus *$a) + *$a", "(same(*$a) + same(*$a)) + *$a"),
    hands_on("handed_on", "(peek *$a) + read($a)", "read(&*$a) + read($a)"),
];

const DECLARATIONS: &str = "scope main;

const meta := scope \"std/meta\";

const SEVEN: u64 = 7;

const Point := struct { x: u64; y: u64; };

const Line := struct { from: Point; to: Point; };

const Chain := struct { line: *mut Line; };

const same := fn(value: u64) -> u64 { return value; };

const read := fn(at: *u64) -> u64 { return *at; };

const raise := fn(at: *mut u64) { *at = *at + 2; };

const next := fn(calls: *mut u64) -> u64 { *calls = *calls + 1; return *calls + 12; };

const made := fn(calls: *mut u64) -> Point { *calls = *calls + 1; return .{ x = *calls + 1, y = *calls + 2 }; };

const given := fn(calls: *mut u64, pointer: *mut u64) -> *mut u64 { *calls = *calls + 1; return pointer; };

const found := fn(calls: *mut u64, line: *mut Line) -> *mut Line { *calls = *calls + 1; return line; };

const (two _ plus _) := fn(first: u64, second: u64) -> meta.Code { return quote { same($first) + same($second) }; };

const (four _ times) := fn(value: u64) -> meta.Code {
    return quote { (two $value plus $value) + (two $value plus $value) };
};

const (peek _) := fn(value: u64) -> meta.Code { return quote { read(&$value) }; };

const (put _ to _) := fn(at: u64, value: u64) -> meta.Code { return quote { { $at = same($value); } }; };

const (across _) := fn(value: Point) -> meta.Code { return quote { $value.x + ($value.y * 2) }; };
";

/// What each function runs around its use: every storage an operand names, and a number that tells all of it after the
/// use, so that a write to another place shows, and a call that ran twice.
const BEFORE: &str = "    let mut calls: u64 = 0;
    let mut number: u64 = 4;
    let mut target: u64 = 5;
    let pointer := &mut target;
    let mut point: Point = .{ x = 3, y = 2 };
    let mut other: Point = .{ x = 6, y = 1 };
    let to_point := &mut other;
    let mut line: Line = .{ from = .{ x = 1, y = 2 }, to = .{ x = 3, y = 4 } };
    let mut far: Line = .{ from = .{ x = 5, y = 6 }, to = .{ x = 7, y = 8 } };
    let to_line := &mut far;
    let chain: Chain = .{ line = to_line };
";

const AFTER: &str = "    let mut told := (got * 100) + calls;
    told = (told * 31) + number;
    told = (told * 31) + target;
    told = (told * 31) + (point.x * 20) + point.y;
    told = (told * 31) + (other.x * 20) + other.y;
    told = (told * 31) + (line.from.x * 20) + line.from.y;
    told = (told * 31) + (line.to.x * 20) + line.to.y;
    told = (told * 31) + (far.from.x * 20) + far.from.y;
    told = (told * 31) + (far.to.x * 20) + far.to.y;
    return told;
";

/// The template of one use and, for each operand, a function that uses it and one that has the same code by hand.
fn program_text(used: &Use, operand_type: &str, operands: &[&Operand]) -> String {
    let takes_flag = used.quote.contains("$on");
    let (pattern, parameters) = if takes_flag { ("(apply _ by _)", ", on: b8") } else { ("(apply _)", "") };
    let mut text = format!(
        "{DECLARATIONS}\nconst {pattern} := fn(a: {operand_type}{parameters}) -> meta.Code {{\n    \
         return quote {{ {} }};\n}};\n",
        used.quote
    );
    let mut main = String::new();
    for (index, operand) in operands.iter().enumerate() {
        let form = format!("apply {}{}", operand.written, if takes_flag { " by on" } else { "" });
        // A name behind which a field or an operator stands is one operand, as `$a` is.
        let name = if operand.name.starts_with('*') { format!("({})", operand.name) } else { operand.name.to_owned() };
        let by_hand = used.by_hand.unwrap_or(used.quote).replace("$on", "on");
        let by_hand = by_hand.replace("$a =", &format!("{} =", operand.name)).replace("$a", &name);
        for (kind, held, got) in [("template", "", form), ("by_hand", operand.held, by_hand)] {
            write!(
                text,
                "\nconst {kind}_{index} := fn(on: b8) -> u64 {{\n{BEFORE}    {held}\n    let got: u64 = {got};\n\
                 {AFTER}}};\n"
            )
            .expect("writing to a string succeeds");
        }
        for flag in [false, true] {
            for kind in ["template", "by_hand"] {
                writeln!(main, "    decimal_put({kind}_{index}({flag}));\n    byte_put(32);").expect("it writes");
            }
        }
    }
    text + &format!("\nconst main := fn() {{\n{main}}};\n")
}

/// Runs one use of every operand that has it, and names those whose template does not give what the code by hand does.
fn use_compare(used: &Use, operand_type: &str, operands: &[Operand]) -> Result<(), String> {
    let operands: Vec<&Operand> = operands.iter().filter(|operand| operand.is_writable || !used.writes).collect();
    let source = program_text(used, operand_type, &operands);
    let name = format!("lower_operand_{}_{}", operand_type.replace('*', "to_"), used.name);
    let (code, output) = program_run(&name, &source);
    let told: Vec<&str> = output.split_whitespace().collect();
    if code != 0 || told.len() != operands.len() * 4 {
        return Err(format!("{operand_type}, {}: exit {code}, {} numbers\n{source}", used.name, told.len()));
    }
    let mut wrong = String::new();
    for (index, pair) in told.chunks(2).enumerate() {
        if pair[0] != pair[1] {
            let (operand, flag) = (operands[index / 2].written, index % 2 == 1);
            let line = format!("{operand_type}, {}, `{operand}`, {flag}: {} for {}\n", used.name, pair[0], pair[1]);
            wrong.push_str(&line);
        }
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}

#[test]
fn an_operand_means_what_it_means_written_by_hand() {
    let groups = [("u64", NUMBERS, NUMBER_USES), ("Point", POINTS, POINT_USES), ("*u64", POINTERS, POINTER_USES)];
    let mut failures = Vec::new();
    for (operand_type, operands, uses) in groups {
        failures.extend(uses.iter().filter_map(|used| use_compare(used, operand_type, operands).err()));
    }
    assert!(failures.is_empty(), "{} uses fail:\n{}", failures.len(), failures.join("\n"));
}
