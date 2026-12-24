//! Patterns nested through payloads and pointers, R-212, natively: arms that cover together, and generated `switch`es
//! whose arms a model written apart from the compiler takes over every value of their types.

use std::fmt::Write as _;

use backend::codegen_llvm::CodegenOptions;
use harness::sim::{Random, SeededTest, seeded_run};

use super::{database_with, exiting, program_module, source_run};
use crate::module_run_with;

// ------------------------------------------------------------------------------------------------ generated switches

/// The values of a `u8` a generated program has, the last of which no pattern names.
const BYTES: [u8; 4] = [0, 1, 2, 200];

/// The most values a type a `switch` is over has.
const VALUES_MAX: usize = 90;

const MODULUS: u64 = 1_000_003;

#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    Truth,
    Byte,
    /// A union by its index among the program's.
    Union(usize),
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Datum {
    Truth(bool),
    Byte(u8),
    Variant(usize, Option<Box<Datum>>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Shape {
    Any,
    Name(usize),
    Truth(bool),
    Byte(u8),
    /// `None` for a payload the pattern leaves out.
    Variant(usize, Option<Box<Shape>>),
}

struct Case {
    alternatives: Vec<Shape>,
    names: Vec<Kind>,
    /// The guard asks whether the digest of the first name is odd.
    guarded: bool,
}

impl Case {
    /// The values the first pattern that holds of `datum` gives the names.
    fn names_of<'datum>(&self, datum: &'datum Datum) -> Option<Vec<Option<&'datum Datum>>> {
        self.alternatives.iter().find_map(|shape| {
            let mut names = vec![None; self.names.len()];
            holds(shape, datum, &mut names).then_some(names)
        })
    }
}

struct Program<'random> {
    random: &'random mut Random,
    /// Each union's variants, `None` for one without a payload.
    unions: Vec<Vec<Option<Kind>>>,
    text: String,
}

impl Program<'_> {
    fn draw(&mut self, limit: usize) -> usize {
        self.random.below(limit as u64) as usize
    }

    fn kind(&mut self, depth: usize) -> Kind {
        match self.draw(if depth == 0 { 2 } else { 6 }) {
            0 => Kind::Truth,
            1 => Kind::Byte,
            _ if self.unions.is_empty() => Kind::Truth,
            _ => Kind::Union(self.draw(self.unions.len())),
        }
    }

    fn kind_text(&self, kind: &Kind) -> String {
        match kind {
            Kind::Truth => "b8".to_owned(),
            Kind::Byte => "u8".to_owned(),
            Kind::Union(index) => format!("Union{index}"),
        }
    }

    /// How many values `data` gives, without building them.
    fn data_count(&self, kind: &Kind) -> usize {
        match kind {
            Kind::Truth => 2,
            Kind::Byte => BYTES.len(),
            Kind::Union(index) => {
                let payloads = self.unions[*index].iter().map(|payload| payload.as_ref());
                payloads.map(|payload| payload.map_or(1, |kind| self.data_count(kind))).fold(0, usize::saturating_add)
            }
        }
    }

    fn data(&self, kind: &Kind) -> Vec<Datum> {
        match kind {
            Kind::Truth => vec![Datum::Truth(false), Datum::Truth(true)],
            Kind::Byte => BYTES.map(Datum::Byte).to_vec(),
            Kind::Union(index) => {
                let variants = self.unions[*index].iter().enumerate();
                let data = variants.flat_map(|(index, payload)| match payload {
                    None => vec![Datum::Variant(index, None)],
                    Some(payload) => {
                        let data = self.data(payload).into_iter();
                        data.map(|datum| Datum::Variant(index, Some(Box::new(datum)))).collect()
                    }
                });
                data.collect()
            }
        }
    }

    /// A pattern over a kind whose names join `names`, or one without any where it is `None`.
    fn shape(&mut self, kind: &Kind, depth: usize, names: &mut Option<Vec<Kind>>) -> Shape {
        match self.draw(8) {
            0 => return Shape::Any,
            1 | 2 => {
                if let Some(names) = names {
                    names.push(kind.clone());
                    return Shape::Name(names.len() - 1);
                }
            }
            _ => {}
        }
        match kind {
            _ if depth == 0 => Shape::Any,
            Kind::Truth => Shape::Truth(self.draw(2) == 1),
            Kind::Byte => Shape::Byte(BYTES[self.draw(BYTES.len() - 1)]),
            Kind::Union(index) => {
                let variants = self.unions[*index].clone();
                let variant = self.draw(variants.len());
                let payload = variants[variant].as_ref().filter(|_| self.draw(5) > 0);
                Shape::Variant(variant, payload.map(|payload| Box::new(self.shape(payload, depth - 1, names))))
            }
        }
    }

    fn union_declare(&mut self, index: usize) {
        let mut variants = Vec::new();
        for _ in 0..1 + self.draw(4) {
            let has_payload = self.draw(3) > 0;
            variants.push(has_payload.then(|| self.kind(1)));
        }
        let mut text = format!("const Union{index} := union {{\n");
        for (variant, payload) in variants.iter().enumerate() {
            let payload = payload.as_ref().map(|payload| format!(": {}", self.kind_text(payload)));
            text.push_str(&format!("    v{variant}{};\n", payload.unwrap_or_default()));
        }
        text.push_str("};\n\n");
        self.text.push_str(&text);
        self.unions.push(variants);
    }

    /// A union of few enough values.
    fn switched_kind(&mut self) -> Kind {
        loop {
            let kind = self.kind(3);
            if !matches!(kind, Kind::Truth | Kind::Byte) && self.data_count(&kind) <= VALUES_MAX {
                return kind;
            }
        }
    }

    /// Cases that take every value of `data`, each reached by one the cases before it leave, whatever guards say,
    /// R-046.
    fn cases(&mut self, kind: &Kind, data: &[Datum]) -> Vec<Case> {
        let mut cases: Vec<Case> = Vec::new();
        let mut left: Vec<&Datum> = data.iter().collect();
        for _ in 0..CASES_DRAWN {
            let case = self.case(kind);
            if !left.iter().any(|datum| case.names_of(datum).is_some()) {
                continue;
            }
            if !case.guarded {
                left.retain(|datum| case.names_of(datum).is_none());
            }
            cases.push(case);
        }
        // The byte no pattern names stands for every other one, so with no value left the cases cover the kind.
        if !left.is_empty() {
            cases.push(Case { alternatives: vec![Shape::Any], names: Vec::new(), guarded: false });
        }
        cases
    }

    fn arms_text(&mut self, cases: &[Case], functions: &mut Vec<(Kind, String)>) -> String {
        let mut arms = String::new();
        for (position, case) in cases.iter().enumerate() {
            let patterns: Vec<String> = case.alternatives.iter().map(shape_text).collect();
            let mut sum = (position + 1).to_string();
            let mut guard = String::new();
            for (name, kind) in case.names.iter().enumerate() {
                let digest = self.digest_text(kind, &format!("name{name}"), functions);
                if name == 0 && case.guarded {
                    guard = format!(" if {digest} % 2 == 1");
                }
                sum = sum_text(&sum, &digest);
            }
            arms.push_str(&format!("        case {}{guard} {{ {sum} }}\n", patterns.join(", ")));
        }
        arms
    }

    fn case(&mut self, kind: &Kind) -> Case {
        let mut names = Some(Vec::new());
        let first = self.shape(kind, 5, &mut names);
        let names = names.unwrap_or_default();
        let mut alternatives = vec![first];
        if names.is_empty() {
            for _ in 0..self.draw(3) {
                alternatives.push(self.shape(kind, 5, &mut None));
            }
        } else if names.len() == 1 && self.draw(2) == 0 {
            // Another pattern that gives the one name a value of the same kind, wherever it lies.
            for _ in 0..8 {
                let mut again = Some(Vec::new());
                let other = self.shape(kind, 5, &mut again);
                if again.as_ref() == Some(&names) {
                    alternatives.push(other);
                    break;
                }
            }
        }
        let guarded = !names.is_empty() && self.draw(4) == 0;
        Case { alternatives, names, guarded }
    }

    /// The digest of a value the program computes, by its own function for each kind but the scalars.
    fn digest_text(&mut self, kind: &Kind, value: &str, functions: &mut Vec<(Kind, String)>) -> String {
        match kind {
            Kind::Truth => return format!("truth({value})"),
            Kind::Byte => return format!("byte({value})"),
            _ => {}
        }
        if let Some(index) = functions.iter().position(|(known, _)| known == kind) {
            return format!("digest{index}({value})");
        }
        let index = functions.len();
        functions.push((kind.clone(), String::new()));
        let mut body = String::new();
        match kind {
            Kind::Union(union) => {
                body.push_str("    return switch value {\n");
                for (variant, payload) in self.unions[*union].clone().iter().enumerate() {
                    let arm = match payload {
                        None => format!("case .v{variant} {{ {} }}", variant + 11),
                        Some(payload) => {
                            let digest = self.digest_text(payload, "held", functions);
                            format!("case .v{variant}(held) {{ {} }}", sum_text(&(variant + 11).to_string(), &digest))
                        }
                    };
                    writeln!(body, "        {arm}").expect("a string is written");
                }
                body.push_str("    };\n");
            }
            Kind::Truth | Kind::Byte => {}
        }
        let kind = self.kind_text(kind);
        functions[index].1 = format!("const digest{index} := fn(value: {kind}) -> u64 {{\n{body}}};\n\n");
        format!("digest{index}({value})")
    }
}

/// The sum so far with one more digest. The first is a literal, whose product is written out.
fn sum_text(sum: &str, digest: &str) -> String {
    match sum.parse::<u64>() {
        Ok(first) => format!("({} + {digest}) % {MODULUS}", first * 31),
        Err(_) => format!("({sum} * 31 + {digest}) % {MODULUS}"),
    }
}

fn shape_text(shape: &Shape) -> String {
    match shape {
        Shape::Any => "_".to_owned(),
        Shape::Name(index) => format!("name{index}"),
        Shape::Truth(value) => value.to_string(),
        Shape::Byte(value) => value.to_string(),
        Shape::Variant(variant, None) => format!(".v{variant}"),
        Shape::Variant(variant, Some(payload)) => format!(".v{variant}({})", shape_text(payload)),
    }
}

fn datum_text(datum: &Datum) -> String {
    match datum {
        Datum::Truth(value) => value.to_string(),
        Datum::Byte(value) => value.to_string(),
        Datum::Variant(variant, None) => format!(".v{variant}"),
        Datum::Variant(variant, Some(payload)) => format!(".v{variant}({})", datum_text(payload)),
    }
}

/// Whether a pattern holds of a value, which it then gives its names.
fn holds<'datum>(shape: &Shape, datum: &'datum Datum, names: &mut [Option<&'datum Datum>]) -> bool {
    match (shape, datum) {
        (Shape::Any, _) => true,
        (Shape::Name(index), _) => {
            names[*index] = Some(datum);
            true
        }
        (Shape::Truth(wanted), Datum::Truth(value)) => wanted == value,
        (Shape::Byte(wanted), Datum::Byte(value)) => wanted == value,
        (Shape::Variant(wanted, shape), Datum::Variant(variant, payload)) => {
            wanted == variant
                && match (shape, payload) {
                    (Some(shape), Some(payload)) => holds(shape, payload, names),
                    _ => true,
                }
        }
        _ => panic!("{shape:?} is no pattern over {datum:?}"),
    }
}

fn digest(datum: &Datum) -> u64 {
    match datum {
        Datum::Truth(value) => u64::from(*value) + 3,
        Datum::Byte(value) => u64::from(*value) + 5,
        Datum::Variant(variant, None) => *variant as u64 + 11,
        Datum::Variant(variant, Some(payload)) => ((*variant as u64 + 11) * 31 + digest(payload)) % MODULUS,
    }
}

/// The digests of the names of the first case that takes a value, after the case's number: what a generated function
/// returns. A guard is asked once, of the names of the first pattern that holds.
fn taken(cases: &[Case], datum: &Datum) -> Option<(usize, u64)> {
    cases.iter().enumerate().find_map(|(index, case)| {
        let names = case.names_of(datum)?;
        let digests: Vec<u64> =
            names.into_iter().map(|name| digest(name.expect("a pattern gives its names"))).collect();
        if case.guarded && digests[0].is_multiple_of(2) {
            return None;
        }
        Some((index, digests.iter().fold(index as u64 + 1, |sum, digest| (sum * 31 + digest) % MODULUS)))
    })
}

/// How many cases are drawn for a `switch`; the ones no value reaches are left out.
const CASES_DRAWN: usize = 12;

const SWITCHES: usize = 8;

/// A program of `switch`es over generated types, each reached by value and through a pointer, that names those which do
/// not give what `taken` does.
fn program_text(random: &mut Random) -> String {
    let mut program = Program { random, unions: Vec::new(), text: String::new() };
    program.text.push_str("scope main;\n\nconst io := scope \"std/io\";\n\n");
    for index in 0..3 {
        program.union_declare(index);
    }
    program.text.push_str(
        "const truth := fn(value: b8) -> u64 {\n    if value { return 4; }\n    return 3;\n};\n\n\
         const byte := fn(value: u8) -> u64 {\n    let wide: u64 = value;\n    return wide + 5;\n};\n\n",
    );
    let mut functions = Vec::new();
    let mut checks = String::new();
    for index in 0..SWITCHES {
        let kind = program.switched_kind();
        let data = program.data(&kind);
        let cases = program.cases(&kind, &data);
        let arms = program.arms_text(&cases, &mut functions);
        let kind_name = program.kind_text(&kind);
        let expected = data.iter().fold(0, |sum, datum| {
            let (_, given) = taken(&cases, datum).expect("a case takes every value");
            (sum * 31 + given) % MODULUS
        });
        program.text.push_str(&switch_text(&format!("value{index}"), &kind_name, &arms));
        program.text.push_str(&switch_text(&format!("pointer{index}"), &format!("*{kind_name}"), &arms));
        checks.push_str(&checks_text(index, &kind_name, &data, expected));
    }
    for (_, function) in &functions {
        program.text.push_str(function);
    }
    let main = format!("const main := fn() {{\n{checks}    io.println(\"done\");\n}};\n");
    program.text.push_str(&main);
    program.text
}

fn switch_text(name: &str, parameter: &str, arms: &str) -> String {
    format!("const {name} := fn(value: {parameter}) -> u64 {{\n    return switch value {{\n{arms}    }};\n}};\n\n")
}

/// The statements that sum what both functions of a `switch` give for each value, and name one whose sum is not
/// `expected`.
fn checks_text(index: usize, kind: &str, data: &[Datum], expected: u64) -> String {
    let mut lines = format!("    let mut value_sum{index}: u64 = 0;\n    let mut pointer_sum{index}: u64 = 0;\n");
    for (position, datum) in data.iter().enumerate() {
        let held = format!("held{index}_{position}");
        let datum = datum_text(datum);
        lines.push_str(&format!("    let {held}: {kind} = {datum};\n"));
        for (name, given) in [("value", &datum), ("pointer", &format!("&{held}"))] {
            let sum = format!("{name}_sum{index}");
            lines.push_str(&format!("    {sum} = ({sum} * 31 + {name}{index}({given})) % {MODULUS};\n"));
        }
    }
    for name in ["value", "pointer"] {
        lines.push_str(&format!("    if {name}_sum{index} != {expected} {{ io.println(\"{name}{index}\"); }}\n"));
    }
    lines
}

#[test]
fn generated_switches_take_the_arm_their_model_does() {
    let test = SeededTest::new("backend", "lower::matching::generated_switches_take_the_arm_their_model_does", 40);
    seeded_run(&test, |seed| {
        let source = program_text(&mut Random::from_seed(seed));
        let run = source_run(&format!("switches_{}", seed.0), source.as_bytes());
        if run.code == 0 && run.stdout == "done\n" {
            return Ok(());
        }
        Err(format!("code {}, {}{}\n{source}", run.code, run.stdout, run.stderr))
    });
}

/// Arms that take a union's values only together, with no `case _` behind them.
#[test]
fn arms_that_cover_together_need_no_wildcard() {
    let source = "scope main;

@c_import const putchar: fn(character: s32) -> s32;

const Inner := union { empty; long: b8; };

const Outer := union { left: Inner; right: Inner; none; };

const letter := fn(outer: Outer) -> s32 {
    return switch outer {
        case .left(.long(true)) { 65 }
        case .right(.empty), .none { 66 }
        case .left(.empty) { 67 }
        case .right(.long(_)) { 68 }
        case .left(.long(false)) { 69 }
    };
};

const main := fn() {
    let first := putchar(letter(.left(.empty)));
    let second := putchar(letter(.left(.long(true))));
    let third := putchar(letter(.left(.long(false))));
    let fourth := putchar(letter(.right(.long(true))));
    let fifth := putchar(letter(.right(.empty)));
    let sixth := putchar(letter(.none));
};
";
    let run = source_run("covering_arms", source.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "CAEDBB"), "{}", run.stderr);
}

/// A guard may write what its `switch` matches, R-276: the arms after it take the value it leaves, and one none of them
/// takes traps `tag`.
#[test]
fn a_guard_that_changes_the_matched_value_leaves_it_to_the_arms_after_it() {
    let source = "scope main;

const io := scope \"std/io\";

const Step := union { first; second; third; };

const change := fn(step: *mut Step, into: Step) -> b8 {
    *step = into;
    return false;
};

const name_taken := fn(into: Step) -> String {
    let mut step: Step = .second;
    let at := &mut step;
    return switch at {
        case .first { \"first\" }
        case .second if change(at, into) { \"changed\" }
        case .second { \"second\" }
        case .third { \"third\" }
    };
};

const main := fn() {
    io.println(name_taken(.second));
    io.println(name_taken(.third));
    io.println(name_taken(.first));
};
";
    let run = source_run("changing_guard", source.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (101, "second\nthird\n"), "{}", run.stderr);
    assert!(run.stderr.starts_with("trap: tag at "), "{}", run.stderr);
}

/// Memory from C may hold a variant no value of the program has, R-046: an arm written for it runs, and one left out
/// traps `tag`. It holds in `debug` and in `release`.
#[test]
fn a_variant_without_a_value_from_c_takes_its_arm_or_traps() {
    let options = [CodegenOptions::host(), CodegenOptions::release()];
    for (mode, options) in ["debug", "release"].into_iter().zip(&options) {
        let source = exiting(
            "@c_import(.{ symbol = \"calloc\" })\n\
             const outcome_zeroed: fn(count: u64, size: u64) -> *mut Outcome;\n\n\
             const Outcome := union { stuck: noreturn; done: u32; };\n\n\
             const written := fn(outcome: *Outcome) -> s32 {\n    \
             return switch outcome { case .done(_) { 1 } case .stuck(_) { 2 } };\n};\n\n\
             const named := fn(outcome: *Outcome) -> s32 {\n    \
             return switch outcome { case .done(_) { 1 } case .stuck(reason) { 20 } };\n};\n\n\
             const wildcard := fn(outcome: *Outcome) -> s32 {\n    \
             return switch outcome { case .done(_) { 1 } case _ { 200 } };\n};\n\n\
             const left_out := fn(outcome: *Outcome) -> s32 {\n    \
             return switch outcome { case .done(_) { 1 } };\n};\n",
            "    let outcome := outcome_zeroed(1, 8);\n    \
             if written(outcome) + named(outcome) + wildcard(outcome) != 222 {\n        exit(1);\n    }\n    \
             exit(left_out(outcome));\n",
        );
        let module = program_module(&database_with(source.as_bytes()), &format!("without_value_{mode}"));
        let run = module_run_with(module, options);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.code, Some(101), "{mode}: {stderr}");
        assert!(stderr.starts_with("trap: tag at "), "{mode}: {stderr}");
    }
}
