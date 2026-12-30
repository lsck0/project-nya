//! Enums beside their C twins, R-037: generated enums written as nya and as C, clang's of the same underlying type,
//! equal in size, in the integer of each value, in the arm a `switch` takes and in what an integer converts to.

use std::fmt::Write;
use std::path::Path;

use fuzz::differential::{clang_link, process_run};
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};

use super::program_run;

const ENUMS: usize = 6;
const VALUES_MAX: u64 = 7;
const PROBES: usize = 6;

/// An integer type of both languages.
struct Backing {
    nya: &'static str,
    c: &'static str,
    signed: bool,
    bits: u32,
}

const BACKINGS: [Backing; 8] = [
    Backing { nya: "u8", c: "uint8_t", signed: false, bits: 8 },
    Backing { nya: "u16", c: "uint16_t", signed: false, bits: 16 },
    Backing { nya: "u32", c: "uint32_t", signed: false, bits: 32 },
    Backing { nya: "u64", c: "uint64_t", signed: false, bits: 64 },
    Backing { nya: "s8", c: "int8_t", signed: true, bits: 8 },
    Backing { nya: "s16", c: "int16_t", signed: true, bits: 16 },
    Backing { nya: "s32", c: "int32_t", signed: true, bits: 32 },
    Backing { nya: "s64", c: "int64_t", signed: true, bits: 64 },
];

impl Backing {
    fn minimum(&self) -> i128 {
        if self.signed { -(1 << (self.bits - 1)) } else { 0 }
    }

    fn maximum(&self) -> i128 {
        if self.signed { (1 << (self.bits - 1)) - 1 } else { (1 << self.bits) - 1 }
    }

    /// An integer of the type, its smallest and largest often among them.
    fn draw(&self, random: &mut Random) -> i128 {
        match random.below(4) {
            0 => self.minimum(),
            1 => self.maximum(),
            2 => (self.minimum() + i128::from(random.below(5))).min(self.maximum()),
            _ => i128::from(random.below(100)),
        }
    }

    /// The integer as C writes it, whose smallest `int64_t` is no literal.
    fn c_literal(&self, integer: i128) -> String {
        if !self.signed {
            return format!("{integer}u");
        }
        if integer == i128::from(i64::MIN) { "(-9223372036854775807 - 1)".to_owned() } else { integer.to_string() }
    }
}

struct Member {
    integer: i128,
    /// Whether the declaration writes the integer or counts it on from the value before.
    stated: bool,
}

struct Enumeration {
    backing: &'static Backing,
    open: bool,
    members: Vec<Member>,
    probes: Vec<i128>,
}

impl Enumeration {
    fn generate(random: &mut Random) -> Self {
        let backing = &BACKINGS[random.below(BACKINGS.len() as u64) as usize];
        let mut members: Vec<Member> = Vec::new();
        for _ in 0..=random.below(VALUES_MAX) {
            let counted = members.last().map_or(0, |last| last.integer + 1);
            let stated = random.below(2) == 0 || counted > backing.maximum();
            let integer = if stated { backing.draw(random) } else { counted };
            if members.iter().all(|member| member.integer != integer) {
                members.push(Member { integer, stated });
            } else {
                break;
            }
        }
        if members.is_empty() {
            members.push(Member { integer: 0, stated: false });
        }
        let probes = (0..PROBES).map(|_| backing.draw(random)).collect();
        Self { backing, open: random.below(3) == 0, members, probes }
    }

    fn nya_write(&self, index: usize, program: &mut String, main: &mut String) -> std::fmt::Result {
        let Backing { nya: backing, signed, bits, .. } = *self.backing;
        let open = if self.open { "open " } else { "" };
        write!(program, "const E{index} := enum {open}{backing} {{")?;
        for (position, member) in self.members.iter().enumerate() {
            let stated = if member.stated { format!(" = {}", member.integer) } else { String::new() };
            write!(program, " v{position}{stated};")?;
        }
        writeln!(program, " }};\n\nconst show{index} := fn(value: E{index}) {{")?;
        let number = "meta.enum_value(value)";
        match (signed, bits) {
            (true, 64) => writeln!(program, "    signed_put({number});")?,
            (true, _) => writeln!(program, "    signed_put(s64.({number}));")?,
            (false, 64) => writeln!(program, "    decimal_put({number});")?,
            (false, _) => writeln!(program, "    decimal_put(u64.({number}));")?,
        }
        writeln!(program, "    byte_put(58);\n    decimal_put(switch value {{")?;
        for position in 0..self.members.len() {
            writeln!(program, "        case .v{position}: {{ {position} }};")?;
        }
        if self.open {
            writeln!(program, "        case _: {{ 99 }};")?;
        }
        writeln!(program, "    }});\n    byte_put(10);\n}};\n")?;
        writeln!(program, "const probe{index} := fn(number: {backing}) {{")?;
        writeln!(program, "    switch E{index}.from_value(number) {{")?;
        writeln!(program, "        case .some(value): {{ show{index}(value); }};")?;
        writeln!(program, "        case .none: {{ byte_put(45); byte_put(10); }};\n    }}\n}};\n")?;

        writeln!(main, "    decimal_put(meta.size_of(E{index}));\n    byte_put(10);")?;
        writeln!(main, "    let values{index} := meta.values(E{index});")?;
        writeln!(main, "    for index in 0..values{index}.count {{ show{index}(values{index}[index]); }}")?;
        for probe in &self.probes {
            writeln!(main, "    probe{index}({probe});")?;
        }
        Ok(())
    }

    fn c_write(&self, index: usize, program: &mut String, main: &mut String) -> std::fmt::Result {
        let backing = self.backing;
        write!(program, "enum E{index} : {} {{", backing.c)?;
        for (position, member) in self.members.iter().enumerate() {
            let stated =
                if member.stated { format!(" = {}", backing.c_literal(member.integer)) } else { String::new() };
            write!(program, " E{index}_v{position}{stated},")?;
        }
        writeln!(program, " }};\nstatic void show{index}(enum E{index} value) {{\n    int arm = 99;")?;
        writeln!(program, "    switch (value) {{")?;
        for position in 0..self.members.len() {
            writeln!(program, "        case E{index}_v{position}: arm = {position}; break;")?;
        }
        writeln!(program, "        default: break;\n    }}")?;
        writeln!(program, "    printf(\"%llu:%d\\n\", (unsigned long long)value, arm);\n}}")?;
        writeln!(program, "static void probe{index}({} number) {{\n    switch (number) {{", backing.c)?;
        for position in 0..self.members.len() {
            writeln!(program, "        case E{index}_v{position}:")?;
        }
        let other = if self.open { format!("show{index}(number)") } else { "puts(\"-\")".to_owned() };
        writeln!(program, "            show{index}(number); break;\n        default: {other};\n    }}\n}}")?;

        writeln!(main, "    printf(\"%zu\\n\", sizeof(enum E{index}));")?;
        for position in 0..self.members.len() {
            writeln!(main, "    show{index}(E{index}_v{position});")?;
        }
        for probe in &self.probes {
            writeln!(main, "    probe{index}({});", backing.c_literal(*probe))?;
        }
        Ok(())
    }
}

/// `signed_put` writes the unsigned integer of a signed one's bits.
const NYA_HEAD: &str = "scope main;

const meta := scope \"std/meta\";

const signed_put := fn(number: s64) {
    let mut bits: u64 = 0;
    let to := meta.bytes_mut(&mut bits);
    let from := meta.bytes(&number);
    for index in 0..to.count { to[index] = from[index]; }
    decimal_put(bits);
};

";

const C_HEAD: &str = "#include <stdint.h>\n#include <stdio.h>\n\n";

/// The program of a seed as nya and as C.
fn programs(seed: Seed) -> Result<(String, String), std::fmt::Error> {
    let mut random = Random::from_seed(seed);
    let (mut nya, mut c) = (NYA_HEAD.to_owned(), C_HEAD.to_owned());
    let (mut nya_main, mut c_main) = (String::new(), String::new());
    for index in 0..ENUMS {
        let enumeration = Enumeration::generate(&mut random);
        enumeration.nya_write(index, &mut nya, &mut nya_main)?;
        enumeration.c_write(index, &mut c, &mut c_main)?;
    }
    write!(nya, "const main := fn() {{\n{nya_main}}};\n")?;
    write!(c, "int main(void) {{\n{c_main}}}\n")?;
    Ok((nya, c))
}

/// `<` and its like read the answer of the enum's own `compare`, which here turns the order of the integers around.
#[test]
fn an_attached_compare_orders_an_enum() {
    let program = format!(
        "{NYA_HEAD}const Order := enum {{ less; equal; greater; }};
const Level := enum s8 {{ high = -5; middle; low = 9; }};

const Level.compare := fn(left: *Level, right: *Level) -> Order {{
    let left_number := meta.enum_value(left);
    let right_number := meta.enum_value(right);
    if left_number > right_number {{ return .less; }}
    if left_number < right_number {{ return .greater; }}
    return .equal;
}};

const bit_put := fn(holds: b8) {{ decimal_put(if holds {{ 1 }} else {{ 0 }}); }};

const main := fn() {{
    let levels := meta.values(Level);
    for left in 0..levels.count {{
        for right in 0..levels.count {{
            bit_put(levels[left] < levels[right]);
            bit_put(levels[left] <= levels[right]);
            bit_put(levels[left] > levels[right]);
            bit_put(levels[left] >= levels[right]);
            byte_put(32);
        }}
    }}
}};
"
    );
    let (equal, less, greater) = ("0101 ", "1100 ", "0011 ");
    let expected = [equal, greater, greater, less, equal, greater, less, less, equal].concat();
    assert_eq!(program_run("enum_order", &program), (0, expected));
}

/// C takes and gives an enum as its integer, as an argument, a result and a field, one that an open enum does not name
/// among them.
#[test]
fn an_enum_crosses_to_c_as_its_integer() {
    let program = "scope main;

const meta := scope \"std/meta\";

const Letter := enum open u32 {
    A = 65;
    a = 97;
    line_end = 10;
};
const Digit := enum u8 { seven = 55; };

const Event := struct {
    kind: Letter = .a;
    letters: Letter[2] = .{ .A, .line_end };
};

@c_import const toupper: fn(character: Letter) -> Letter;
@c_import const putchar: fn(character: Letter) -> s32;
@c_import(.{ symbol = \"putchar_unlocked\" }) const digit_print: fn(character: Digit) -> s32;
@c_import const calloc: fn(count: u64, size: u64) -> *mut Event;
@c_import const memset: fn(memory: *mut Event, byte: s32, size: u64) -> *mut Event;

const main := fn() {
    let upper := toupper(.a);
    if upper == .A { putchar(upper); }
    digit_print(.seven);
    let event := calloc(1, meta.size_of(Event));
    event.kind = .a;
    if event.kind != .A { putchar(event.kind); }
    let filled := memset(event, 65, meta.size_of(Letter));
    switch filled.kind {
        case .A: { putchar(.line_end); };
        case _: { putchar(.a); };
    }
    let made := Event.{};
    putchar(made.letters[0]);
    putchar(made.letters[1]);
};
";
    assert_eq!(program_run("enum_in_c", program), (0, "A7aaA\n".to_owned()));
}

#[test]
fn enums_equal_their_c_twins_in_size_values_arms_and_conversions() {
    let name = "lower::enums::enums_equal_their_c_twins_in_size_values_arms_and_conversions";
    let platform = Platform::real();
    let directory = Path::new(super::BUILD_DIRECTORY).join("enums");
    seeded_run(&SeededTest::new("backend", name, 40), |seed| {
        let (nya, c) = programs(seed).map_err(|error| error.to_string())?;
        let (source, program) = (directory.join("twin.c"), directory.join("twin"));
        platform.files.write(&source, c.as_bytes()).map_err(|error| error.to_string())?;
        clang_link(&platform, &[&source], &program, Path::new("."))?;
        let expected = process_run(&platform, &program, &[], Path::new("."))?.succeeded(&program)?;
        let expected = String::from_utf8_lossy(&expected).into_owned();
        let (code, printed) = program_run("enums", &nya);
        if code != 0 || printed != expected {
            return Err(format!("exit {code}\n{printed}\ndiffers from C's\n{expected}\n{nya}\n{c}"));
        }
        Ok(())
    });
}

/// An enum in the parts of other types, in generics, in constants the interpreter gave and matched by a constant, its
/// integers as wide and as negative as they come. Each line that holds is one `1`.
#[test]
fn an_enum_stands_wherever_a_value_does() {
    let program = "scope main;

const meta := scope \"std/meta\";

const Way := enum { north; east; south; };
const Wide := enum open u128 { low = 1; high = 340282366920938463463374607431768211455; };
const Deep := enum s128 { least = -170141183460469231731687303715884105728; next; };
const Small := enum s8 { minimum = -128; zero = 0; maximum = 127; };

const Holder := struct { way: Way = .east; more: Way[2] = .{ .north, .south }; small: Small = .maximum; };
const Found := union { one: Way; many: Holder; nothing; };
const Pair := struct(A: type, B: type) { left: A; right: B; };

const index_of := fn(value: $T) -> u64 {
    let mut index: u64 = 0;
    for one in meta.values(T) {
        if one == value { return index; }
        index += 1;
    }
    return 99;
};
const next_of := fn(way: Way) -> Way {
    return switch way { case .north: { .east }; case .east: { .south }; case .south: { .north }; };
};
const digit_of := fn(found: Found) -> u64 {
    return switch found {
        case .one(.north), .many(_): { 1 };
        case .one(LAST): { 2 };
        case .one(.east): { 3 };
        case .nothing: { 4 };
    };
};

const LAST := next_of(.east);
const LAST_INDEX := index_of(LAST);
const LEAST := meta.enum_value(Small.minimum);
const TABLE: Way[3] = .{ .south, next_of(.south), .east };

const holds_put := fn(holds: b8) { decimal_put(if holds { 1 } else { 0 }); };

const main := fn() {
    holds_put(LAST_INDEX == 2 and LEAST == -128);
    holds_put(TABLE[0] == LAST and TABLE[1] == .north);
    holds_put(index_of(Wide.high) == 1 and index_of(Small.maximum) == 2);
    holds_put(meta.enum_value(Wide.high) == 340282366920938463463374607431768211455);
    holds_put(meta.enum_value(Deep.least) < 0);
    let next := Deep.from_value(-170141183460469231731687303715884105727);
    holds_put(switch next { case .some(.next): { true }; case _: { false }; });
    let mut holder := Holder.{};
    let written := &mut holder;
    written.more[1] = .east;
    holds_put(holder.more[1] == .east and holder.small == .maximum);
    let pair: Pair(Way, Small) = .{ left = .south, right = .minimum };
    holds_put(pair.left == LAST and pair.right == .minimum);
    holds_put(meta.size_of(Pair(Way, Wide)) == 32);
    byte_put(10);
    decimal_put(digit_of(.one(.north)));
    decimal_put(digit_of(.one(.south)));
    decimal_put(digit_of(.one(.east)));
    decimal_put(digit_of(.many(holder)));
    decimal_put(digit_of(.nothing));
};
";
    assert_eq!(program_run("enum_everywhere", program), (0, "111111111\n12314".to_owned()));
}
