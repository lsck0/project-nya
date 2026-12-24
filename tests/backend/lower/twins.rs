//! Floats and vectors beside their C twins, R-042, R-045: one generated program written as nya and as C, clang's at
//! `-O0` without contraction, over inputs of every bit pattern, equal in every bit of every result, a NaN's aside,
//! which R-042 leaves open.

use std::fmt::Write;
use std::path::Path;

use fuzz::differential::{clang_link, process_run};
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};

use super::program_run;

const FUNCTIONS: usize = 6;
const INPUTS: u64 = 48;
const DEPTH: u32 = 4;
/// The words an input takes: two `f64`, two `f32` and the four lanes of two `f32x4` and two `f64x2`.
const INPUT_WORDS: u64 = 16;

/// The numbers an operation's rounding, sign or range turns on, as an `f64`'s and an `f32`'s bits.
const EDGES: [(u64, u32); 12] = [
    (0, 0),
    (1 << 63, 1 << 31),
    (0x7ff0 << 48, 0x7f80_0000),
    (0xfff0 << 48, 0xff80_0000),
    (0x7ff8 << 48, 0x7fc0_0000),
    (1, 1),
    (0x000f_ffff_ffff_ffff, 0x007f_ffff),
    (0x0010 << 48, 0x0080_0000),
    (0x7fef_ffff_ffff_ffff, 0x7f7f_ffff),
    (0x3ff0 << 48, 0x3f80_0000),
    (0x3ff0_0000_0000_0001, 0x3f80_0001),
    (0xbfe0 << 48, 0xbf00_0000),
];

/// One expression in both languages.
struct Twin {
    nya: String,
    c: String,
}

impl Twin {
    fn both(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { nya: text.clone(), c: text }
    }

    fn of(parts: &[&Twin], write: impl Fn(&[&str]) -> (String, String)) -> Self {
        let nya: Vec<&str> = parts.iter().map(|part| part.nya.as_str()).collect();
        let c: Vec<&str> = parts.iter().map(|part| part.c.as_str()).collect();
        Self { nya: write(&nya).0, c: write(&c).1 }
    }

    fn joined(left: &Twin, operator: &str, right: &Twin) -> Self {
        Self::of(&[left, right], |sides| {
            let text = format!("({} {operator} {})", sides[0], sides[1]);
            (text.clone(), text)
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Double,
    Single,
    Singles,
    Doubles,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Double, Self::Single, Self::Singles, Self::Doubles];

    fn name(self) -> &'static str {
        ["f64", "f32", "f32x4", "f64x2"][self as usize]
    }

    /// The names of its two parameters and of its constant.
    fn names(self) -> [&'static str; 3] {
        [["a", "b", "k"], ["c", "d", "l"], ["v", "w", "v"], ["p", "q", "p"]][self as usize]
    }

    fn lanes(self) -> &'static str {
        if self == Self::Singles { "xyzw" } else { "xy" }
    }
}

struct Generator {
    random: Random,
}

impl Generator {
    fn draw(&mut self, limit: usize) -> usize {
        self.random.below(limit as u64) as usize
    }

    fn value(&mut self, kind: Kind, depth: u32) -> Twin {
        if depth == 0 {
            return Twin::both(kind.names()[self.draw(3)]);
        }
        let next = depth - 1;
        match self.draw(8) {
            0..4 => {
                let operator = ["+", "-", "*", "/"][self.draw(4)];
                Twin::joined(&self.value(kind, next), operator, &self.value(kind, next))
            }
            4 => {
                let inner = self.value(kind, next);
                Twin::of(&[&inner], |inner| (format!("(-{})", inner[0]), format!("(-{})", inner[0])))
            }
            5 => {
                let (holds, then, other) = (self.truth(next), self.value(kind, next), self.value(kind, next));
                Twin::of(&[&holds, &then, &other], |parts| {
                    (
                        format!("(if {} {{ {} }} else {{ {} }})", parts[0], parts[1], parts[2]),
                        format!("({} ? {} : {})", parts[0], parts[1], parts[2]),
                    )
                })
            }
            _ => match kind {
                Kind::Double | Kind::Single => {
                    let vector = if kind == Kind::Double { Kind::Doubles } else { Kind::Singles };
                    let lane = vector.lanes().as_bytes()[self.draw(vector.lanes().len())] as char;
                    let inner = self.value(vector, next);
                    Twin::of(&[&inner], |inner| (format!("{}.{lane}", inner[0]), format!("{}.{lane}", inner[0])))
                }
                Kind::Singles | Kind::Doubles => self.vector(kind, next),
            },
        }
    }

    /// A vector by a form only vectors have.
    fn vector(&mut self, kind: Kind, depth: u32) -> Twin {
        let scalar = if kind == Kind::Singles { Kind::Single } else { Kind::Double };
        let names = kind.lanes().as_bytes();
        match self.draw(5) {
            // A matrix by a vector, whose sums round at every step in one order.
            0 => {
                let count = names.len();
                let parts: Vec<Twin> = (0..=count).map(|_| self.value(kind, depth.min(1))).collect();
                Twin::of(&parts.iter().collect::<Vec<_>>(), |parts| {
                    let (matrix, vector) = (parts[..count].join(", "), parts[count]);
                    let name = if kind == Kind::Singles { "f32x4x4" } else { "f64x2x2" };
                    (format!("({name}.{{ {matrix} }} * {vector})"), format!("product{count}({matrix}, {vector})"))
                })
            }
            // Three lanes, whose fourth no operator may show.
            1 if kind == Kind::Singles => {
                let parts: Vec<Twin> = (0..4).map(|_| self.value(scalar, depth.min(1))).collect();
                Twin::of(&parts.iter().collect::<Vec<_>>(), |parts| {
                    let (lanes, last) = (parts[..3].join(", "), parts[3]);
                    (
                        format!("f32x4.{{ (f32x3.{{ {lanes} }} / {last}).zxy, {last} }}"),
                        format!("three4((f32x3){{ {lanes} }} / {last}, {last})"),
                    )
                })
            }
            2 => {
                let lanes: String = names.iter().map(|_| names[self.draw(names.len())] as char).collect();
                let inner = self.value(kind, depth);
                Twin::of(&[&inner], |inner| (format!("{}.{lanes}", inner[0]), format!("{}.{lanes}", inner[0])))
            }
            3 => {
                let operator = ["+", "-", "*", "/"][self.draw(4)];
                let (vector, scalar) = (self.value(kind, depth), self.value(scalar, depth));
                if self.draw(2) == 0 {
                    Twin::joined(&vector, operator, &scalar)
                } else {
                    Twin::joined(&scalar, operator, &vector)
                }
            }
            _ => {
                let parts: Vec<Twin> = names.iter().map(|_| self.value(scalar, depth.min(1))).collect();
                Twin::of(&parts.iter().collect::<Vec<_>>(), |parts| {
                    let (name, parts) = (kind.name(), parts.join(", "));
                    (format!("{name}.{{ {parts} }}"), format!("(({name}){{ {parts} }})"))
                })
            }
        }
    }

    fn truth(&mut self, depth: u32) -> Twin {
        let kind = Kind::ALL[self.draw(4)];
        let (left, right) = (self.value(kind, depth.min(1)), self.value(kind, depth.min(1)));
        if matches!(kind, Kind::Singles | Kind::Doubles) {
            let (operator, all) = if self.draw(2) == 0 { ("==", "all") } else { ("!=", "any") };
            let lanes = kind.lanes().len();
            return Twin::of(&[&left, &right], |sides| {
                (
                    format!("({} {operator} {})", sides[0], sides[1]),
                    format!("{all}{lanes}({} {operator} {})", sides[0], sides[1]),
                )
            });
        }
        let compared = Twin::joined(&left, ["<", "<=", ">", ">=", "==", "!="][self.draw(6)], &right);
        if depth == 0 || self.draw(3) > 0 {
            return compared;
        }
        let other = self.truth(depth - 1);
        let (word, sign) = if self.draw(2) == 0 { ("and", "&&") } else { ("or", "||") };
        Twin::of(&[&compared, &other], |sides| {
            (format!("({} {word} {})", sides[0], sides[1]), format!("({} {sign} {})", sides[0], sides[1]))
        })
    }

    /// A word whose bits are an `f64`, or whose low half is an `f32`.
    fn word(&mut self, single: bool) -> u64 {
        let bits = self.random.next_u64();
        let edge = EDGES[self.draw(EDGES.len())];
        match (self.draw(3), single) {
            (0, false) => edge.0,
            (0, true) => u64::from(edge.1),
            // Numbers of like size, whose sums round and cancel.
            (1, false) => bits >> 12 | (0x3fc + bits % 8) << 52,
            (1, true) => bits >> 41 | (0x7c + bits % 8) << 23,
            (_, false) => bits,
            (_, true) => bits & 0xffff_ffff,
        }
    }
}

const NYA_HEAD: &str = "scope main;

const meta := scope \"std/meta\";

const f64_of := fn(bits: u64) -> f64 {
    let mut value: f64 = 0;
    let bytes := meta.bytes_mut(&mut value);
    let from := meta.bytes(&bits);
    for index in 0..bytes.count { bytes[index] = from[index]; }
    return value;
};

const f32_of := fn(bits: u64) -> f32 {
    let mut value: f32 = 0;
    let bytes := meta.bytes_mut(&mut value);
    let from := meta.bytes(&bits);
    for index in 0..bytes.count { bytes[index] = from[index]; }
    return value;
};

const mix := fn(digest: u64, bytes: Slice(*u8), number: b8) -> u64 {
    let mut mixed := digest;
    for index in 0..bytes.count {
        let byte: u64 = if number { bytes[index] } else { 1 };
        mixed = (mixed % 4294967296) * 1000003 + byte + 1;
    }
    return mixed;
};

const mix_f64 := fn(digest: u64, value: f64) -> u64 {
    return mix(digest, meta.bytes(&value), value == value);
};

const mix_f32 := fn(digest: u64, value: f32) -> u64 {
    return mix(digest, meta.bytes(&value), value == value);
};

const mix_f32x4 := fn(digest: u64, value: f32x4) -> u64 {
    return mix_f32(mix_f32(mix_f32(mix_f32(digest, value.x), value.y), value.z), value.w);
};

const mix_f64x2 := fn(digest: u64, value: f64x2) -> u64 {
    return mix_f64(mix_f64(digest, value.x), value.y);
};

";

const C_HEAD: &str = "#pragma STDC FP_CONTRACT OFF
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef double f64;
typedef float f32;
typedef float f32x4 __attribute__((ext_vector_type(4)));
typedef double f64x2 __attribute__((ext_vector_type(2)));
typedef float f32x3 __attribute__((ext_vector_type(3)));
typedef int32_t s32x4 __attribute__((ext_vector_type(4)));
typedef int64_t s64x2 __attribute__((ext_vector_type(2)));

static int all4(s32x4 lanes) { return lanes.x && lanes.y && lanes.z && lanes.w; }
static int any4(s32x4 lanes) { return lanes.x || lanes.y || lanes.z || lanes.w; }
static int all2(s64x2 lanes) { return lanes.x && lanes.y; }
static int any2(s64x2 lanes) { return lanes.x || lanes.y; }

static f32x4 three4(f32x3 value, f32 last) { return (f32x4){ value.z, value.x, value.y, last }; }
static f32x4 product4(f32x4 a, f32x4 b, f32x4 c, f32x4 d, f32x4 v) {
    f32x4 sum = a * v.x;
    sum = sum + b * v.y;
    sum = sum + c * v.z;
    return sum + d * v.w;
}
static f64x2 product2(f64x2 a, f64x2 b, f64x2 v) {
    f64x2 sum = a * v.x;
    return sum + b * v.y;
}

static f64 f64_of(uint64_t bits) { f64 value; memcpy(&value, &bits, 8); return value; }
static f32 f32_of(uint64_t bits) { f32 value; memcpy(&value, &bits, 4); return value; }

static uint64_t mix(uint64_t digest, const void *start, int count, int number) {
    const unsigned char *bytes = start;
    for (int index = 0; index < count; index += 1) {
        digest = (digest % 4294967296u) * 1000003u + (number ? bytes[index] : 1u) + 1u;
    }
    return digest;
}
static uint64_t mix_f64(uint64_t digest, f64 value) { return mix(digest, &value, 8, value == value); }
static uint64_t mix_f32(uint64_t digest, f32 value) { return mix(digest, &value, 4, value == value); }
static uint64_t mix_f32x4(uint64_t digest, f32x4 value) {
    return mix_f32(mix_f32(mix_f32(mix_f32(digest, value.x), value.y), value.z), value.w);
}
static uint64_t mix_f64x2(uint64_t digest, f64x2 value) { return mix_f64(mix_f64(digest, value.x), value.y); }

";

/// The program of a seed as nya and as C.
fn programs(seed: Seed) -> (String, String) {
    let mut generator = Generator { random: Random::from_seed(seed) };
    let (mut nya, mut c) = (NYA_HEAD.to_owned(), C_HEAD.to_owned());
    let mut calls = (String::new(), String::new());
    let input = |open: [&str; 2], close: &str| {
        let word = |index: u64| format!("words[start + {index}]");
        let single = |index: u64| format!("f32_of({})", word(index));
        let double = |index: u64| format!("f64_of({})", word(index));
        let singles =
            |from: u64| format!("{} {}{close}", open[0], (from..from + 4).map(single).collect::<Vec<_>>().join(", "));
        let doubles =
            |from: u64| format!("{} {}{close}", open[1], (from..from + 2).map(double).collect::<Vec<_>>().join(", "));
        [double(0), double(1), single(2), single(3), singles(4), singles(8), doubles(12), doubles(14)].join(", ")
    };
    for index in 0..FUNCTIONS {
        let kind = Kind::ALL[index % Kind::ALL.len()];
        let (name, value) = (kind.name(), generator.value(kind, DEPTH));
        let constant = ["0.1", "3.0", "1.5", "0.3333333333333333", "123456.789"][generator.draw(5)];
        writeln!(
            nya,
            "const f{index} := fn(a: f64, b: f64, c: f32, d: f32, v: f32x4, w: f32x4, p: f64x2, q: f64x2) -> {name} \
             {{\n    let k: f64 = {constant};\n    let l: f32 = {constant};\n    return {};\n}};\n",
            value.nya
        )
        .expect("a string takes every write");
        writeln!(
            c,
            "static {name} f{index}(f64 a, f64 b, f32 c, f32 d, f32x4 v, f32x4 w, f64x2 p, f64x2 q) {{\n    \
             const f64 k = {constant};\n    const f32 l = {constant}f;\n    return {};\n}}\n",
            value.c
        )
        .expect("a string takes every write");
        let nya_input = input(["f32x4.{", "f64x2.{"], " }");
        let c_input = input(["(f32x4){", "(f64x2){"], " }");
        writeln!(calls.0, "        decimal_put(mix_{name}(7, f{index}({nya_input})));\n        byte_put(10);")
            .expect("a string takes every write");
        writeln!(calls.1, "        printf(\"%llu\\n\", (unsigned long long)mix_{name}(7, f{index}({c_input})));")
            .expect("a string takes every write");
    }
    let words: Vec<u64> =
        (0..INPUTS * INPUT_WORDS).map(|index| generator.word(matches!(index % INPUT_WORDS, 2..12))).collect();
    let list = |suffix: &str| words.iter().map(|word| format!("{word}{suffix}")).collect::<Vec<_>>().join(", ");
    write!(
        nya,
        "const main := fn() {{\n    let words: u64[{}] = .{{ {} }};\n    let inputs: u64 = {INPUTS};\n    \
         for input in 0..inputs {{\n        let start := input * {INPUT_WORDS};\n{}    }}\n}};\n",
        words.len(),
        list(""),
        calls.0
    )
    .expect("a string takes every write");
    write!(
        c,
        "int main(void) {{\n    static const uint64_t words[] = {{ {} }};\n    \
         for (int input = 0; input < {INPUTS}; input += 1) {{\n        int start = input * {INPUT_WORDS};\n{}    }}\n}}\n",
        list("u"),
        calls.1
    )
    .expect("a string takes every write");
    (nya, c)
}

#[test]
fn floats_and_vectors_equal_their_c_twins_in_every_bit() {
    let name = "lower::twins::floats_and_vectors_equal_their_c_twins_in_every_bit";
    let platform = Platform::real();
    let directory = Path::new(super::BUILD_DIRECTORY).join("twins");
    seeded_run(&SeededTest::new("backend", name, 40), |seed| {
        let (nya, c) = programs(seed);
        let (source, program) = (directory.join("twin.c"), directory.join("twin"));
        platform.files.write(&source, c.as_bytes()).map_err(|error| error.to_string())?;
        clang_link(&platform, &[&source], &program, Path::new("."))?;
        let expected = process_run(&platform, &program, &[], Path::new("."))?.succeeded(&program)?;
        let expected = String::from_utf8_lossy(&expected).into_owned();
        let (code, printed) = program_run("twins", &nya);
        if code != 0 || printed != expected {
            let differs = printed.lines().zip(expected.lines()).position(|(ours, c)| ours != c);
            let at = differs.map(|line| (line / FUNCTIONS, line % FUNCTIONS));
            return Err(format!("exit {code}; (input, function) {at:?} differs from C's\n{nya}\n{c}"));
        }
        Ok(())
    });
}
