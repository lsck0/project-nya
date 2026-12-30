//! Tuples, R-213, R-279, and patterns nested through them, payloads and pointers, R-212, natively: a program of each
//! form, and generated `switch`es whose arms a model written apart from the compiler takes over every value of their
//! types.

use std::fmt::Write as _;

use backend::codegen_llvm::CodegenOptions;
use harness::sim::{Random, SeededTest, seeded_run};

use super::{database_with, exiting, program_module, source_run};
use crate::module_run_with;

const TUPLES: &str = r#"scope main;

const io := scope "std/io";

const show := fn(holds: b8, name: String) {
    if not holds { io.println("WRONG"); }
    io.println(name);
};

const Shape := union {
    circle: u32;
    pair: (u32, u8);
    maybe: ?u32;
    none;
};

const bounds := fn() -> (u32, u32) {
    return (2, 7);
};

const width := fn(span: (u32, u32)) -> u32 {
    return span.1 - span.0;
};

const first_wide := fn(value: (u64, (u16, u32))) -> u64 {
    return value.0;
};

const nested := fn(small: u8, large: u32) -> (u32, (u8, u32)) {
    return (large, (small, large));
};

const swapped := fn(value: (u32, u32)) -> ?(u32, u32) {
    let (left, right) := value;
    return .some((right, left));
};

const matched := fn(left: u32, right: u32) -> u32 {
    if let (4, other) := (left, right) { return other; }
    if let (other, 5) := (left, right) { return other + 100; }
    return 0;
};

const measure := fn(shape: Shape) -> u32 {
    return switch shape {
        case .circle(radius): { radius };
        case .pair((large, _)): { large };
        case .maybe(_): { 3 };
        case .none: { 0 };
    };
};

const reads := fn(pair: (*u32, u32)) -> u32 {
    return *pair.0 + pair.1;
};

const main := fn() {
    let (low, high) := bounds();
    show(low == 2 and high == 7, "taken apart");
    let pair := (4, 1);
    show(pair.0 == 4 and pair.1 == 1, "read by position");
    show(width(bounds()) == 5, "passed and returned");
    let (whole, (small, large)) := nested(3, 9);
    show(whole == 9 and small == 3 and large == 9, "in one another");
    let narrow: (u8, (u16, u8)) = (1, (2, 3));
    let wide: (u64, (u16, u32)) = narrow;
    show(wide.0 == 1 and wide.1.0 == 2 and wide.1.1 == 3 and first_wide(narrow) == 1, "converted part by part");
    show(matched(4, 8) == 8 and matched(3, 5) == 103 and matched(1, 2) == 0, "matched");
    show(measure(.pair((5, 6))) == 5 and measure(.maybe(.none)) == 3 and measure(.circle(1)) == 1, "a payload");
    if let .some((left, right)) := swapped((1, 2)) {
        show(left == 2 and right == 1, "an optional");
    }
    let mut (first, second) := bounds();
    first = first + 1;
    second += first;
    show(first == 3 and second == 10, "every name mutable");
    let mut held := bounds();
    held.0 = 40;
    let (start, end) := &mut held;
    *end = 41;
    show(*start == 40 and held.1 == 41, "through a pointer");
    show(reads((&mut held.0, 2)) == 42, "a writing pointer read");
    let writers: (*mut u32, u32) = (&mut held.1, 1);
    show(reads(writers) == 42, "a writing pointer in a part");
    let rows: (u32, u32)[3] = .{ (1, 1), (2, 3), (4, 4) };
    let mut total: u32 = 0;
    for (left, right) in rows[..] {
        if left == right { continue; }
        total = total + right;
    }
    show(total == 3, "walked");
};
"#;

#[test]
fn tuples_are_built_read_taken_apart_and_converted() {
    let run = source_run("tuples", TUPLES.as_bytes());
    let lines: Vec<&str> = run.stdout.lines().collect();
    let expected = [
        "taken apart",
        "read by position",
        "passed and returned",
        "in one another",
        "converted part by part",
        "matched",
        "a payload",
        "an optional",
        "every name mutable",
        "through a pointer",
        "a writing pointer read",
        "a writing pointer in a part",
        "walked",
    ];
    assert_eq!((run.code, lines), (0, expected.to_vec()), "{}", run.stderr);
}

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
    Tuple(Vec<Kind>),
    /// A union by its index among the program's.
    Union(usize),
    /// `?*T`.
    OptionalPointer(Box<Kind>),
    /// What a name behind a pointer is bound to, `*T`.
    Pointer(Box<Kind>),
}

impl Kind {
    /// What a name bound to a value of the kind is once the value lies behind a pointer.
    fn behind_pointer(self) -> Self {
        if matches!(self, Self::Pointer(_)) { self } else { Self::Pointer(Box::new(self)) }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Datum {
    Truth(bool),
    Byte(u8),
    Tuple(Vec<Datum>),
    Variant(usize, Option<Box<Datum>>),
    Absent,
    /// A pointer to the value.
    Present(Box<Datum>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Shape {
    Any,
    Name(usize),
    Truth(bool),
    Byte(u8),
    Tuple(Vec<Shape>),
    /// `None` for a payload the pattern leaves out.
    Variant(usize, Option<Box<Shape>>),
    Absent,
    /// `.some` with a pattern of the value behind the pointer.
    Present(Option<Box<Shape>>),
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
    /// The locals that optional pointers point to, by their type and value, each after those it points to.
    pointees: Vec<(String, String)>,
    text: String,
}

impl Program<'_> {
    fn draw(&mut self, limit: usize) -> usize {
        self.random.below(limit as u64) as usize
    }

    fn kind(&mut self, depth: usize) -> Kind {
        match self.draw(if depth == 0 { 2 } else { 8 }) {
            0 => Kind::Truth,
            1 => Kind::Byte,
            2 | 3 if !self.unions.is_empty() => Kind::Union(self.draw(self.unions.len())),
            4 | 5 => Kind::OptionalPointer(Box::new(self.kind(depth - 1))),
            _ => {
                let count = 2 + self.draw(2);
                Kind::Tuple((0..count).map(|_| self.kind(depth - 1)).collect())
            }
        }
    }

    fn kind_text(&self, kind: &Kind) -> String {
        match kind {
            Kind::Truth => "b8".to_owned(),
            Kind::Byte => "u8".to_owned(),
            Kind::Tuple(parts) => {
                let parts: Vec<String> = parts.iter().map(|part| self.kind_text(part)).collect();
                format!("({})", parts.join(", "))
            }
            Kind::Union(index) => format!("Union{index}"),
            Kind::OptionalPointer(pointee) => format!("?*{}", self.kind_text(pointee)),
            Kind::Pointer(pointee) => format!("*{}", self.kind_text(pointee)),
        }
    }

    /// How many values `data` gives, without building them.
    fn data_count(&self, kind: &Kind) -> usize {
        match kind {
            Kind::Truth => 2,
            Kind::Byte => BYTES.len(),
            Kind::Tuple(parts) => parts.iter().map(|part| self.data_count(part)).fold(1, usize::saturating_mul),
            Kind::Union(index) => {
                let payloads = self.unions[*index].iter().map(|payload| payload.as_ref());
                payloads.map(|payload| payload.map_or(1, |kind| self.data_count(kind))).fold(0, usize::saturating_add)
            }
            Kind::OptionalPointer(pointee) => self.data_count(pointee).saturating_add(1),
            Kind::Pointer(_) => panic!("only a name is a pointer"),
        }
    }

    fn data(&self, kind: &Kind) -> Vec<Datum> {
        match kind {
            Kind::Truth => vec![Datum::Truth(false), Datum::Truth(true)],
            Kind::Byte => BYTES.map(Datum::Byte).to_vec(),
            Kind::Tuple(parts) => parts.iter().fold(vec![Datum::Tuple(Vec::new())], |wholes, part| {
                let data = self.data(part);
                let extended = wholes.iter().flat_map(|whole| {
                    let Datum::Tuple(held) = whole else { panic!("a tuple's data are tuples") };
                    data.iter().map(|datum| Datum::Tuple([held.as_slice(), std::slice::from_ref(datum)].concat()))
                });
                extended.collect()
            }),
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
            Kind::OptionalPointer(pointee) => {
                let present = self.data(pointee).into_iter().map(|datum| Datum::Present(Box::new(datum)));
                [Datum::Absent].into_iter().chain(present).collect()
            }
            Kind::Pointer(_) => panic!("only a name is a pointer"),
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
            Kind::Tuple(parts) => Shape::Tuple(parts.iter().map(|part| self.shape(part, depth - 1, names)).collect()),
            Kind::Union(index) => {
                let variants = self.unions[*index].clone();
                let variant = self.draw(variants.len());
                let payload = variants[variant].as_ref().filter(|_| self.draw(5) > 0);
                Shape::Variant(variant, payload.map(|payload| Box::new(self.shape(payload, depth - 1, names))))
            }
            Kind::OptionalPointer(_) if self.draw(3) == 0 => Shape::Absent,
            Kind::OptionalPointer(_) if self.draw(5) == 0 => Shape::Present(None),
            Kind::OptionalPointer(pointee) => {
                let named_before = names.as_ref().map_or(0, Vec::len);
                let shape = self.shape(pointee, depth - 1, names);
                for name in names.iter_mut().flat_map(|names| &mut names[named_before..]) {
                    *name = name.clone().behind_pointer();
                }
                Shape::Present(Some(Box::new(shape)))
            }
            Kind::Pointer(_) => panic!("only a name is a pointer"),
        }
    }

    /// A value as the program writes it. What an optional pointer points to is a local.
    fn datum_text(&mut self, kind: &Kind, datum: &Datum) -> String {
        match (kind, datum) {
            (_, Datum::Truth(value)) => value.to_string(),
            (_, Datum::Byte(value)) => value.to_string(),
            (Kind::Tuple(kinds), Datum::Tuple(parts)) => {
                let parts: Vec<String> =
                    kinds.iter().zip(parts).map(|(kind, part)| self.datum_text(kind, part)).collect();
                format!("({})", parts.join(", "))
            }
            (_, Datum::Variant(variant, None)) => format!(".v{variant}"),
            (Kind::Union(index), Datum::Variant(variant, Some(payload))) => {
                let kind = self.unions[*index][*variant].clone().expect("the variant has a payload");
                format!(".v{variant}({})", self.datum_text(&kind, payload))
            }
            (_, Datum::Absent) => ".none".to_owned(),
            (Kind::OptionalPointer(kind), Datum::Present(pointee)) => {
                let pointee = (self.kind_text(kind), self.datum_text(kind, pointee));
                let known = self.pointees.iter().position(|known| *known == pointee);
                let index = known.unwrap_or(self.pointees.len());
                if known.is_none() {
                    self.pointees.push(pointee);
                }
                format!(".some(&pointee{index})")
            }
            _ => panic!("{datum:?} is no value of {kind:?}"),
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

    /// A tuple or a union of few enough values.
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
            arms.push_str(&format!("        case {}{guard}: {{ {sum} }};\n", patterns.join(", ")));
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
            // A pointer passes as the value it points to, R-283.
            Kind::Pointer(pointee) => return self.digest_text(pointee, value, functions),
            _ => {}
        }
        if let Some(index) = functions.iter().position(|(known, _)| known == kind) {
            return format!("digest{index}({value})");
        }
        let index = functions.len();
        functions.push((kind.clone(), String::new()));
        let mut body = String::new();
        match kind {
            Kind::Tuple(parts) => {
                let mut sum = "7".to_owned();
                for (position, part) in parts.iter().enumerate() {
                    let digest = self.digest_text(part, &format!("value.{position}"), functions);
                    sum = sum_text(&sum, &digest);
                }
                writeln!(body, "    return {sum};").expect("a string is written");
            }
            Kind::Union(union) => {
                body.push_str("    return switch value {\n");
                for (variant, payload) in self.unions[*union].clone().iter().enumerate() {
                    let arm = match payload {
                        None => format!("case .v{variant}: {{ {} }};", variant + 11),
                        Some(payload) => {
                            let digest = self.digest_text(payload, "held", functions);
                            format!("case .v{variant}(held): {{ {} }};", sum_text(&(variant + 11).to_string(), &digest))
                        }
                    };
                    writeln!(body, "        {arm}").expect("a string is written");
                }
                body.push_str("    };\n");
            }
            Kind::OptionalPointer(pointee) => {
                let digest = sum_text("12", &self.digest_text(pointee, "held", functions));
                writeln!(
                    body,
                    "    return switch value {{ case .none: {{ 11 }}; case .some(held): {{ {digest} }}; }};"
                )
                .expect("a string is written");
            }
            Kind::Truth | Kind::Byte | Kind::Pointer(_) => {}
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
        Shape::Tuple(parts) => format!("({})", parts.iter().map(shape_text).collect::<Vec<_>>().join(", ")),
        Shape::Variant(variant, None) => format!(".v{variant}"),
        Shape::Variant(variant, Some(payload)) => format!(".v{variant}({})", shape_text(payload)),
        Shape::Absent => ".none".to_owned(),
        Shape::Present(None) => ".some".to_owned(),
        Shape::Present(Some(payload)) => format!(".some({})", shape_text(payload)),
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
        (Shape::Tuple(shapes), Datum::Tuple(parts)) => {
            shapes.iter().zip(parts).all(|(shape, part)| holds(shape, part, names))
        }
        (Shape::Variant(wanted, shape), Datum::Variant(variant, payload)) => {
            wanted == variant
                && match (shape, payload) {
                    (Some(shape), Some(payload)) => holds(shape, payload, names),
                    _ => true,
                }
        }
        (Shape::Absent, Datum::Absent) | (Shape::Present(None), Datum::Present(_)) => true,
        (Shape::Absent, Datum::Present(_)) | (Shape::Present(_), Datum::Absent) => false,
        (Shape::Present(Some(shape)), Datum::Present(pointee)) => holds(shape, pointee, names),
        _ => panic!("{shape:?} is no pattern over {datum:?}"),
    }
}

fn digest(datum: &Datum) -> u64 {
    match datum {
        Datum::Truth(value) => u64::from(*value) + 3,
        Datum::Byte(value) => u64::from(*value) + 5,
        Datum::Tuple(parts) => parts.iter().fold(7, |sum, part| (sum * 31 + digest(part)) % MODULUS),
        Datum::Variant(variant, None) => *variant as u64 + 11,
        Datum::Variant(variant, Some(payload)) => ((*variant as u64 + 11) * 31 + digest(payload)) % MODULUS,
        Datum::Absent => 11,
        Datum::Present(pointee) => (12 * 31 + digest(pointee)) % MODULUS,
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
    let mut program = Program { random, unions: Vec::new(), pointees: Vec::new(), text: String::new() };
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
        let data: Vec<String> = data.iter().map(|datum| program.datum_text(&kind, datum)).collect();
        checks.push_str(&checks_text(index, &kind_name, &data, expected));
    }
    for (_, function) in &functions {
        program.text.push_str(function);
    }
    let mut pointees = String::new();
    for (index, (kind, value)) in program.pointees.iter().enumerate() {
        writeln!(pointees, "    let pointee{index}: {kind} = {value};").expect("a string is written");
    }
    let main = format!("const main := fn() {{\n{pointees}{checks}    io.println(\"done\");\n}};\n");
    program.text.push_str(&main);
    program.text
}

fn switch_text(name: &str, parameter: &str, arms: &str) -> String {
    format!("const {name} := fn(value: {parameter}) -> u64 {{\n    return switch value {{\n{arms}    }};\n}};\n\n")
}

/// The statements that sum what both functions of a `switch` give for each value, and name one whose sum is not
/// `expected`.
fn checks_text(index: usize, kind: &str, data: &[String], expected: u64) -> String {
    let mut lines = format!("    let mut value_sum{index}: u64 = 0;\n    let mut pointer_sum{index}: u64 = 0;\n");
    for (position, datum) in data.iter().enumerate() {
        let held = format!("held{index}_{position}");
        lines.push_str(&format!("    let {held}: {kind} = {datum};\n"));
        for (name, given) in [("value", datum), ("pointer", &format!("&{held}"))] {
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
        case .left(.long(true)): { 65 };
        case .right(.empty), .none: { 66 };
        case .left(.empty): { 67 };
        case .right(.long(_)): { 68 };
        case .left(.long(false)): { 69 };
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

/// A `?*T` is its pointer, without a tag, R-254, wherever a pattern meets one: around a pattern of what it points to,
/// beside another part of a tuple, and in a guard.
#[test]
fn an_optional_pointer_matches_by_its_address_in_every_place() {
    let source = "scope main;

@c_import const putchar: fn(character: s32) -> s32;

const Shape := union { circle: u32; square: u32; empty; };

const nested := fn(shape: ?*Shape) -> s32 {
    return switch shape {
        case .some(.circle(7)): { 65 };
        case .some(.circle(_)): { 66 };
        case .some(.square(_)): { 67 };
        case .some(.empty): { 68 };
        case .none: { 69 };
    };
};

const beside := fn(pair: (?*u32, b8)) -> s32 {
    return switch pair {
        case (.none, true): { 70 };
        case (.some(number), true) if *number == 7: { 71 };
        case (.some(_), _): { 72 };
        case (.none, false): { 73 };
    };
};

const guarded := fn(first: ?*u32, second: ?*u32) -> s32 {
    return switch first {
        case .some(left) if let .some(right) := second: { if *left == *right { 74 } else { 75 } };
        case .some(_): { 76 };
        case .none if let .none := second: { 77 };
        case .none: { 78 };
    };
};

const main := fn() {
    let circle: Shape = .circle(7);
    let wide: Shape = .circle(8);
    let square: Shape = .square(7);
    let empty: Shape = .empty;
    let seven: u32 = 7;
    let eight: u32 = 8;
    let written: s32[14] = .{
        nested(&circle), nested(&wide), nested(&square), nested(&empty), nested(.none),
        beside((.none, true)), beside((&seven, true)), beside((&eight, true)), beside((.none, false)),
        guarded(&seven, &seven), guarded(&seven, &eight), guarded(&seven, .none), guarded(.none, .none),
        guarded(.none, &seven),
    };
    for character in written[..] {
        let printed := putchar(character);
    }
};
";
    let run = source_run("optional_pointer_patterns", source.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "ABCDEFGHIJKLMN"), "{}", run.stderr);
}

/// A null pointer that C gives is `.none`, R-254, held by a tuple, a struct, a union, a `Result` and another optional,
/// each of which keeps its own tag. It holds in `debug` and in `release`.
#[test]
fn a_null_from_c_is_none_in_every_holder() {
    let source = exiting(
        "@c_import const strchr: fn(text: *u8, character: s32) -> ?*u8;\n\n\
         const Held := struct { count: u32; found: ?*u8; };\n\n\
         const Choice := union { empty; first: ?*u8; second: ?*u8; };\n\n\
         const in_tuple := fn(pair: (u32, ?*u8)) -> s32 {\n    \
         return switch pair { case (_, .none): { 1 }; case (3, .some(98)): { 2 }; case (_, .some(_)): { 4 }; };\n};\n\n\
         const in_struct := fn(held: *Held) -> s32 {\n    \
         return switch held.found { case .none: { 1 }; case .some(98): { 2 }; case .some(_): { 4 }; };\n};\n\n\
         const in_union := fn(choice: Choice) -> s32 {\n    return switch choice {\n        \
         case .second(.none): { 1 };\n        case .second(.some(98)): { 2 };\n        case .second(.some(_)): { 4 };\n        \
         case .first(_): { 5 };\n        case .empty: { 6 };\n    };\n};\n\n\
         const looked_up := fn(character: s32) -> Result(?*u8, union { refused; }) {\n    \
         if character == 0 { return .error(.refused); }\n    return strchr(\"abc\", character);\n};\n\n\
         const in_result := fn(result: Result(?*u8, union { refused; })) -> s32 {\n    return switch result {\n        \
         case .value(.none): { 1 };\n        case .value(.some(98)): { 2 };\n        case .value(.some(_)): { 4 };\n        \
         case .error(.refused): { 7 };\n    };\n};\n\n\
         const in_optional := fn(outer: ??*u8) -> s32 {\n    return switch outer {\n        \
         case .none: { 8 };\n        case .some(.none): { 1 };\n        case .some(.some(98)): { 2 };\n        \
         case .some(.some(_)): { 4 };\n    };\n};\n",
        "    let absent := strchr(\"abc\", 122);\n    let present := strchr(\"abc\", 98);\n    \
         let held_absent: Held = .{ count = 3, found = absent };\n    \
         let held_present: Held = .{ count = 3, found = present };\n    \
         if in_tuple((3, absent)) != 1 { exit(1); }\n    if in_tuple((3, present)) != 2 { exit(2); }\n    \
         if in_struct(&held_absent) != 1 { exit(3); }\n    if in_struct(&held_present) != 2 { exit(4); }\n    \
         if in_union(.second(absent)) != 1 { exit(5); }\n    if in_union(.second(present)) != 2 { exit(6); }\n    \
         if in_union(.first(absent)) != 5 { exit(7); }\n    if in_union(.empty) != 6 { exit(8); }\n    \
         if in_result(looked_up(122)) != 1 { exit(9); }\n    if in_result(looked_up(98)) != 2 { exit(10); }\n    \
         if in_result(looked_up(0)) != 7 { exit(11); }\n    \
         if in_optional(.some(absent)) != 1 { exit(12); }\n    if in_optional(.some(present)) != 2 { exit(13); }\n    \
         if in_optional(.none) != 8 { exit(14); }\n    exit(42);\n",
    );
    let run = source_run("null_from_c_held", source.as_bytes());
    assert_eq!(run.code, 42, "{}", run.stderr);
    let module = program_module(&database_with(source.as_bytes()), "null_from_c_held");
    let run = module_run_with(module, &CodegenOptions::release());
    assert_eq!(run.code, Some(42), "{}", String::from_utf8_lossy(&run.stderr));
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
        case .first: { \"first\" };
        case .second if change(at, into): { \"changed\" };
        case .second: { \"second\" };
        case .third: { \"third\" };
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

/// Memory from C may hold a variant no value of the program has, R-046: an arm written for it runs, one left out traps
/// `tag`, and so does a pattern that reads the payload, which has no bytes, in a `case` or in a guard. The trap stands
/// at the `switch`. It holds in `debug` and in `release`.
#[test]
fn a_variant_without_a_value_from_c_takes_its_arm_or_traps() {
    for mode in ["debug", "release"] {
        let calls = [
            "left_out(outcome_zeroed(1, 8))",
            "looks_inside(pair_zeroed(1, 8))",
            "guard_looks_inside(pair_zeroed(1, 8))",
        ];
        for last in calls {
            let source = exiting(
                "@c_import(.{ symbol = \"calloc\" })\n\
                 const outcome_zeroed: fn(count: u64, size: u64) -> *mut Outcome;\n\n\
                 @c_import(.{ symbol = \"calloc\" }) const pair_zeroed: fn(count: u64, size: u64) -> *mut Paired;\n\n\
                 const Outcome := union { stuck: noreturn; done: u32; };\n\n\
                 const Paired := union { pair: (u32, noreturn); done: u32; };\n\n\
                 const written := fn(outcome: *Outcome) -> s32 {\n    \
                 return switch outcome { case .done(_): { 1 }; case .stuck(_): { 2 }; };\n};\n\n\
                 const named := fn(outcome: *Outcome) -> s32 {\n    \
                 return switch outcome { case .done(_): { 1 }; case .stuck(reason): { 20 }; };\n};\n\n\
                 const wildcard := fn(outcome: *Outcome) -> s32 {\n    \
                 return switch outcome { case .done(_): { 1 }; case _: { 200 }; };\n};\n\n\
                 const whole := fn(paired: *Paired) -> s32 {\n    \
                 return switch paired { case .done(_): { 1 }; case .pair(_): { 2000 }; };\n};\n\n\
                 const left_out := fn(outcome: *Outcome) -> s32 {\n    \
                 return switch outcome { case .done(_): { 1 }; };\n};\n\n\
                 const looks_inside := fn(paired: *Paired) -> s32 {\n    \
                 return switch paired { case .done(_): { 1 }; case .pair((0, _)): { 2 }; case .pair(_): { 3 }; };\n};\n\n\
                 const guard_looks_inside := fn(paired: *Paired) -> s32 {\n    \
                 return switch paired { case _ if let .pair((0, _)) := paired: { 2 }; case _: { 3 }; };\n};\n",
                &format!(
                    "    let outcome := outcome_zeroed(1, 8);\n    \
                     let sum := written(outcome) + named(outcome) + wildcard(outcome) + whole(pair_zeroed(1, 8));\n    \
                     if sum != 2222 {{\n        exit(1);\n    }}\n    \
                     exit({last});\n"
                ),
            );
            let called = last.split('(').next().expect("a call names its function");
            let name = format!("without_value_{mode}_{called}");
            if mode == "debug" {
                let run = source_run(&name, source.as_bytes());
                assert_eq!(run.code, 101, "{last}: {}", run.stderr);
                let site = switch_site(&source, called);
                let expected = format!("trap: tag at {}{site}\n", run.path);
                assert_eq!(run.stderr, expected, "{last}");
                continue;
            }
            // The driver runs no release build yet, and a module lowered alone has no places in its file.
            let module = program_module(&database_with(source.as_bytes()), &name);
            let run = module_run_with(module, &CodegenOptions::release());
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert_eq!(run.code, Some(101), "{last}: {stderr}");
            assert!(stderr.starts_with("trap: tag at "), "{last}: {stderr}");
        }
    }
}

/// Where the `switch` of the function `name` stands in `source`, as a trap's report ends: `:line:column`.
fn switch_site(source: &str, name: &str) -> String {
    let function = source.find(&format!("const {name} := ")).expect("the program declares it");
    let before = &source[..function + source[function..].find("switch").expect("it holds a `switch`")];
    let line_start = before.rfind('\n').map_or(0, |line_end| line_end + 1);
    format!(":{}:{}", before.matches('\n').count() + 1, before.len() - line_start + 1)
}
