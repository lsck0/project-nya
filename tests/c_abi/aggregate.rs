//! The aggregate C ABI differential, R-303, both ways: seeded `@c_layout` structs of up to 64 bytes, float-only and
//! mixed, with array and nested struct fields, beside `u128` and `f32x4`, passed by value from nya into C and returned
//! by value back, each result passed on into C, and passed by value from C into nya `@c_export` functions that return
//! them by value, against a C twin of the nya program. Both print what each side received, every float as its bits,
//! and both equal the output the test computes. Each seed builds the C side with the system `cc`, PROJECT_SPEC, P3, or
//! with clang, and only a clang seed draws `u128`, alone or inside a record, since a `u128` is ABI-safe only with
//! clang-built C and gcc passes `__int128` on the stack differently, R-303. Beside it, `f16` crossing as `_Float16` on
//! the host, where clang defines it, R-199.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fuzz::differential::{c_link, object_build, process_run};
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};

const SOURCE_NAME: &str = "main.nl";
const OBJECT_NAME: &str = "main.o";
const CALLEE_NAME: &str = "callee.c";
const CALLER_NAME: &str = "caller.c";
const EXPORTS_NAME: &str = "exports.c";
const NYA_CALLER_NAME: &str = "nya_caller";
const C_CALLER_NAME: &str = "c_caller";
/// The largest struct the differential passes, PROJECT_SPEC, P3.
const RECORD_SIZE_MAX: u64 = 64;
const RECORDS_MAX: u64 = 4;
const FIELDS_MAX: u64 = 6;
const ARRAY_COUNT_MAX: u64 = 4;
const SIGNATURES_MAX: u64 = 4;
const PARAMETERS_MAX: u64 = 6;
/// Floats are eighths in this range, exact in `f32` and in their decimal literal, and `-0.0` among them.
const FLOAT_EIGHTHS_MAX: u64 = 4000;
const EDGE_PER_MILLE: u16 = 400;
const SYSTEM_CC: &str = "cc";
const CLANG: &str = "clang";
const C_HEADER: &str = "#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\n\
typedef float f32x4 __attribute__((vector_size(16)));\n\n\
static inline float nya_f32(uint32_t bits) { float value; memcpy(&value, &bits, 4); return value; }\n\
static inline double nya_f64(uint64_t bits) { double value; memcpy(&value, &bits, 8); return value; }\n\n";
const C_PRINTERS: &str = "static void print_unsigned(unsigned long long value) { printf(\" %llu\", value); }\n\
static void print_signed(long long value) { printf(\" %lld\", value); }\n\
static void print_u128(unsigned __int128 value) {\n    \
printf(\" %016llx%016llx\", (unsigned long long)(value >> 64), (unsigned long long)value);\n}\n\
static void print_f32(float value) { uint32_t bits; memcpy(&bits, &value, 4); printf(\" %08x\", bits); }\n\
static void print_f64(double value) { uint64_t bits; memcpy(&bits, &value, 8); printf(\" %016llx\", (unsigned long long)bits); }\n\
static void print_f32x4(f32x4 value) {\n    for (int lane = 0; lane < 4; lane += 1) {\n        print_f32(value[lane]);\n    }\n}\n\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scalar {
    Unsigned(u32),
    Signed(u32),
    F32,
    F64,
}

const INTEGERS: &[Scalar] = &[
    Scalar::Unsigned(8),
    Scalar::Unsigned(16),
    Scalar::Unsigned(32),
    Scalar::Unsigned(64),
    Scalar::Unsigned(128),
    Scalar::Signed(8),
    Scalar::Signed(16),
    Scalar::Signed(32),
    Scalar::Signed(64),
];
const FLOATS: &[Scalar] = &[Scalar::F32, Scalar::F64];

impl Scalar {
    fn nya(self) -> String {
        match self {
            Self::Unsigned(bits) => format!("u{bits}"),
            Self::Signed(bits) => format!("s{bits}"),
            Self::F32 => "f32".to_owned(),
            Self::F64 => "f64".to_owned(),
        }
    }

    fn c(self) -> String {
        match self {
            Self::Unsigned(128) => "unsigned __int128".to_owned(),
            Self::Unsigned(bits) => format!("uint{bits}_t"),
            Self::Signed(bits) => format!("int{bits}_t"),
            Self::F32 => "float".to_owned(),
            Self::F64 => "double".to_owned(),
        }
    }

    /// Size and alignment as clang lays the type out on `x86_64` and `aarch64`.
    fn size(self) -> u64 {
        match self {
            Self::Unsigned(bits) | Self::Signed(bits) => u64::from(bits / 8),
            Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn draw(self, random: &mut Random) -> Value {
        match self {
            Self::F32 => Value::F32(float_draw(random)),
            Self::F64 => Value::F64(float_draw(random)),
            Self::Unsigned(bits) => {
                let maximum = if bits == 128 { u128::MAX } else { (1_u128 << bits) - 1 };
                let word = (u128::from(random.next_u64()) << 64) | u128::from(random.next_u64());
                let value = if random.happens(EDGE_PER_MILLE) {
                    [0, 1, maximum, maximum / 2][random.below(4) as usize]
                } else {
                    word & maximum
                };
                Value::Unsigned(value, bits)
            }
            Self::Signed(bits) => {
                let maximum = (1_i128 << (bits - 1)) - 1;
                let minimum = -maximum - 1;
                let word = i128::from(random.next_u64() as i64) >> (64 - bits);
                let value = if random.happens(EDGE_PER_MILLE) {
                    [minimum, maximum, 0, -1, 1][random.below(5) as usize]
                } else {
                    word
                };
                Value::Signed(value, bits)
            }
        }
    }
}

/// An eighth within the range, or `-0.0`.
fn float_draw(random: &mut Random) -> f64 {
    if random.happens(EDGE_PER_MILLE / 4) {
        return -0.0;
    }
    (random.below(2 * FLOAT_EIGHTHS_MAX + 1) as f64 - FLOAT_EIGHTHS_MAX as f64) / 8.0
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Field {
    Scalar(Scalar),
    Array(Scalar, u64),
    Record(usize),
}

/// A `@c_layout` struct, float-only or mixed, nesting only records of lower index.
struct Record {
    fields: Vec<Field>,
    size: u64,
    alignment: u64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    Record(usize),
    U128,
    F32x4,
}

#[derive(Clone, Debug)]
enum Value {
    Unsigned(u128, u32),
    Signed(i128, u32),
    F32(f64),
    F64(f64),
    Array(Vec<Value>),
    Record(Vec<Value>),
    Vector([f64; 4]),
}

/// One signature, called from nya into C with `arguments`, C returning `returned`, and from C into nya's export of
/// the same signature with `export_arguments`, nya returning `export_returned`.
struct Call {
    parameters: Vec<Kind>,
    result: Kind,
    arguments: Vec<Value>,
    returned: Value,
    export_arguments: Vec<Value>,
    export_returned: Value,
}

/// `clang` says the C side builds with clang, and only then does the case draw `u128`, alone or inside a record,
/// R-303; otherwise it builds with the system `cc`, PROJECT_SPEC, P3.
struct Case {
    records: Vec<Record>,
    calls: Vec<Call>,
    clang: bool,
}

fn field_layout(records: &[Record], field: &Field) -> (u64, u64) {
    match field {
        Field::Scalar(scalar) => (scalar.size(), scalar.size()),
        Field::Array(scalar, count) => (scalar.size() * count, scalar.size()),
        Field::Record(index) => (records[*index].size, records[*index].alignment),
    }
}

/// C's layout of `fields`: declaration order, natural alignment, the size padded to the largest alignment.
fn record_layout(records: &[Record], fields: &[Field]) -> (u64, u64) {
    let mut offset: u64 = 0;
    let mut alignment: u64 = 1;
    for field in fields {
        let (size, field_alignment) = field_layout(records, field);
        offset = offset.next_multiple_of(field_alignment) + size;
        alignment = alignment.max(field_alignment);
    }
    (offset.next_multiple_of(alignment), alignment)
}

fn records_draw(random: &mut Random, clang: bool) -> Vec<Record> {
    let integers: Vec<Scalar> =
        INTEGERS.iter().copied().filter(|scalar| clang || *scalar != Scalar::Unsigned(128)).collect();
    let mut records: Vec<Record> = Vec::new();
    let mut float_only: Vec<bool> = Vec::new();
    for _ in 0..1 + random.below(RECORDS_MAX) {
        let floats = random.happens(500);
        let scalars = if floats { FLOATS } else { integers.as_slice() };
        let mut fields: Vec<Field> = Vec::new();
        for _ in 0..1 + random.below(FIELDS_MAX) {
            let scalar = if !floats && random.happens(300) {
                FLOATS[random.below(FLOATS.len() as u64) as usize]
            } else {
                scalars[random.below(scalars.len() as u64) as usize]
            };
            let nestable: Vec<usize> = (0..records.len()).filter(|index| float_only[*index] || !floats).collect();
            let field = match random.below(3) {
                1 => Field::Array(scalar, 1 + random.below(ARRAY_COUNT_MAX)),
                2 if !nestable.is_empty() => Field::Record(nestable[random.below(nestable.len() as u64) as usize]),
                _ => Field::Scalar(scalar),
            };
            fields.push(field);
            if record_layout(&records, &fields).0 > RECORD_SIZE_MAX {
                fields.pop();
            }
        }
        if fields.is_empty() {
            fields.push(Field::Scalar(scalars[0]));
        }
        let (size, alignment) = record_layout(&records, &fields);
        records.push(Record { fields, size, alignment });
        float_only.push(floats);
    }
    records
}

fn kind_draw(random: &mut Random, records: &[Record], clang: bool) -> Kind {
    match random.below(10) {
        0 | 1 if clang => Kind::U128,
        2 | 3 => Kind::F32x4,
        _ => Kind::Record(random.below(records.len() as u64) as usize),
    }
}

fn field_draw(random: &mut Random, records: &[Record], field: &Field) -> Value {
    match field {
        Field::Scalar(scalar) => scalar.draw(random),
        Field::Array(scalar, count) => Value::Array((0..*count).map(|_| scalar.draw(random)).collect()),
        Field::Record(index) => record_draw(random, records, *index),
    }
}

fn record_draw(random: &mut Random, records: &[Record], index: usize) -> Value {
    Value::Record(records[index].fields.iter().map(|field| field_draw(random, records, field)).collect())
}

fn value_draw(random: &mut Random, records: &[Record], kind: &Kind) -> Value {
    match kind {
        Kind::U128 => Scalar::Unsigned(128).draw(random),
        Kind::F32x4 => Value::Vector([float_draw(random), float_draw(random), float_draw(random), float_draw(random)]),
        Kind::Record(index) => record_draw(random, records, *index),
    }
}

fn case_draw(seed: Seed) -> Case {
    let mut random = Random::from_seed(seed);
    let clang = random.happens(500);
    let records = records_draw(&mut random, clang);
    let calls = (0..1 + random.below(SIGNATURES_MAX))
        .map(|_| {
            let parameters: Vec<Kind> =
                (0..random.below(PARAMETERS_MAX + 1)).map(|_| kind_draw(&mut random, &records, clang)).collect();
            let result = kind_draw(&mut random, &records, clang);
            let arguments = parameters.iter().map(|kind| value_draw(&mut random, &records, kind)).collect();
            let returned = value_draw(&mut random, &records, &result);
            let export_arguments = parameters.iter().map(|kind| value_draw(&mut random, &records, kind)).collect();
            let export_returned = value_draw(&mut random, &records, &result);
            Call { parameters, result, arguments, returned, export_arguments, export_returned }
        })
        .collect();
    Case { records, calls, clang }
}

fn kind_nya(kind: &Kind) -> String {
    match kind {
        Kind::Record(index) => format!("Record{index}"),
        Kind::U128 => "u128".to_owned(),
        Kind::F32x4 => "f32x4".to_owned(),
    }
}

fn kind_c(kind: &Kind) -> String {
    match kind {
        Kind::Record(index) => format!("Record{index}"),
        Kind::U128 => "unsigned __int128".to_owned(),
        Kind::F32x4 => "f32x4".to_owned(),
    }
}

/// A float literal: the shortest decimal, exact for an eighth, with its sign at zero.
fn float_text(value: f64) -> String {
    format!("{value:?}")
}

/// The value as a nya expression its place types: `.{ ... }` for structs, arrays and vectors, R-102, R-118.
fn value_nya(value: &Value) -> String {
    match value {
        Value::Unsigned(number, _) => number.to_string(),
        Value::Signed(number, _) => number.to_string(),
        Value::F32(number) | Value::F64(number) => float_text(*number),
        Value::Array(items) => format!(".{{ {} }}", items.iter().map(value_nya).collect::<Vec<_>>().join(", ")),
        Value::Record(fields) => {
            let named: Vec<String> = fields
                .iter()
                .enumerate()
                .map(|(index, field)| format!("field_{index} = {}", value_nya(field)))
                .collect();
            format!(".{{ {} }}", named.join(", "))
        }
        Value::Vector(lanes) => {
            format!(".{{ {} }}", lanes.iter().map(|lane| float_text(*lane)).collect::<Vec<_>>().join(", "))
        }
    }
}

/// The value as a C initializer, each float through its bits.
fn value_c(value: &Value) -> String {
    match value {
        Value::Unsigned(number, 128) => {
            format!("((((unsigned __int128){}ULL) << 64) | {}ULL)", number >> 64, number & u128::from(u64::MAX))
        }
        Value::Unsigned(number, bits) => format!("((uint{bits}_t){number}ULL)"),
        Value::Signed(number, bits) if *number >= 0 => format!("((int{bits}_t){number}LL)"),
        Value::Signed(number, bits) => format!("((int{bits}_t)({}LL - 1))", number + 1),
        Value::F32(number) => format!("nya_f32(0x{:08x}u)", (*number as f32).to_bits()),
        Value::F64(number) => format!("nya_f64(0x{:016x}ull)", number.to_bits()),
        Value::Array(items) | Value::Record(items) => {
            format!("{{ {} }}", items.iter().map(value_c).collect::<Vec<_>>().join(", "))
        }
        Value::Vector(lanes) => {
            let lanes: Vec<String> =
                lanes.iter().map(|lane| format!("nya_f32(0x{:08x}u)", (*lane as f32).to_bits())).collect();
            format!("((f32x4){{ {} }})", lanes.join(", "))
        }
    }
}

fn value_typed_c(kind: &Kind, value: &Value) -> String {
    match kind {
        Kind::Record(index) => format!("((Record{index}){})", value_c(value)),
        _ => value_c(value),
    }
}

/// What the C printers write for the value: integers in decimal, `u128` as 32 hex digits, floats as their bits.
fn value_expected(value: &Value, text: &mut String) {
    match value {
        Value::Unsigned(number, 128) => {
            write!(text, " {:016x}{:016x}", number >> 64, number & u128::from(u64::MAX)).expect("a String writes");
        }
        Value::Unsigned(number, _) => write!(text, " {number}").expect("a String writes"),
        Value::Signed(number, _) => write!(text, " {number}").expect("a String writes"),
        Value::F32(number) => write!(text, " {:08x}", (*number as f32).to_bits()).expect("a String writes"),
        Value::F64(number) => write!(text, " {:016x}", number.to_bits()).expect("a String writes"),
        Value::Array(items) | Value::Record(items) => items.iter().for_each(|item| value_expected(item, text)),
        Value::Vector(lanes) => {
            for lane in lanes {
                write!(text, " {:08x}", (*lane as f32).to_bits()).expect("a String writes");
            }
        }
    }
}

fn field_type_nya(field: &Field) -> String {
    match field {
        Field::Scalar(scalar) => scalar.nya(),
        Field::Array(scalar, count) => format!("{}[{count}]", scalar.nya()),
        Field::Record(index) => format!("Record{index}"),
    }
}

fn nya_program(case: &Case) -> String {
    let mut text = "scope main;\n\n".to_owned();
    for (index, record) in case.records.iter().enumerate() {
        writeln!(text, "@c_layout\nconst Record{index} := struct {{").expect("a String writes");
        for (position, field) in record.fields.iter().enumerate() {
            writeln!(text, "    field_{position}: {};", field_type_nya(field)).expect("a String writes");
        }
        text.push_str("};\n\n");
    }
    for (index, call) in case.calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .parameters
            .iter()
            .enumerate()
            .map(|(position, kind)| format!("p{position}: {}", kind_nya(kind)))
            .collect();
        let result = kind_nya(&call.result);
        writeln!(text, "@c_import const callee_{index}: fn({}) -> {result};", parameters.join(", "))
            .expect("a String writes");
        writeln!(text, "@c_import const echo_{index}: fn(value: {result}) -> s32;").expect("a String writes");
        writeln!(text, "@c_import const show_begin_{index}: fn() -> s32;").expect("a String writes");
        for (position, kind) in call.parameters.iter().enumerate() {
            writeln!(text, "@c_import const show_{index}_{position}: fn(value: {}) -> s32;", kind_nya(kind))
                .expect("a String writes");
        }
    }
    text.push_str("@c_import const show_end: fn() -> s32;\n@c_import const exports_call: fn() -> s32;\n");
    for (index, call) in case.calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .parameters
            .iter()
            .enumerate()
            .map(|(position, kind)| format!("p{position}: {}", kind_nya(kind)))
            .collect();
        let result = kind_nya(&call.result);
        writeln!(
            text,
            "\n@c_export(\"export_{index}\")\npub const export_{index} := fn({}) -> {result} {{",
            parameters.join(", ")
        )
        .expect("a String writes");
        writeln!(text, "    let begun := show_begin_{index}();").expect("a String writes");
        for position in 0..call.parameters.len() {
            writeln!(text, "    let shown_{position} := show_{index}_{position}(p{position});")
                .expect("a String writes");
        }
        writeln!(text, "    let ended := show_end();\n    return {};\n}};", value_nya(&call.export_returned))
            .expect("a String writes");
    }
    text.push_str("\nconst main := fn() {\n");
    for (index, call) in case.calls.iter().enumerate() {
        let arguments: Vec<String> = call.arguments.iter().map(value_nya).collect();
        writeln!(text, "    let returned_{index} := callee_{index}({});", arguments.join(", "))
            .expect("a String writes");
        writeln!(text, "    let echoed_{index} := echo_{index}(returned_{index});").expect("a String writes");
    }
    text.push_str("    let exported := exports_call();\n};\n");
    text
}

fn field_c(field: &Field, position: usize) -> String {
    match field {
        Field::Scalar(scalar) => format!("{} field_{position};", scalar.c()),
        Field::Array(scalar, count) => format!("{} field_{position}[{count}];", scalar.c()),
        Field::Record(index) => format!("Record{index} field_{position};"),
    }
}

/// The types and every prototype, which both C files share.
fn c_declarations(case: &Case) -> String {
    let mut text = C_HEADER.to_owned();
    for (index, record) in case.records.iter().enumerate() {
        writeln!(text, "typedef struct Record{index} {{").expect("a String writes");
        for (position, field) in record.fields.iter().enumerate() {
            writeln!(text, "    {}", field_c(field, position)).expect("a String writes");
        }
        writeln!(text, "}} Record{index};\n").expect("a String writes");
    }
    for (index, call) in case.calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .parameters
            .iter()
            .enumerate()
            .map(|(position, kind)| format!("{} p{position}", kind_c(kind)))
            .collect();
        let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
        let result = kind_c(&call.result);
        writeln!(text, "{result} callee_{index}({parameters});").expect("a String writes");
        writeln!(text, "{result} export_{index}({parameters});").expect("a String writes");
        writeln!(text, "int32_t echo_{index}({result} value);").expect("a String writes");
        writeln!(text, "int32_t show_begin_{index}(void);").expect("a String writes");
        for (position, kind) in call.parameters.iter().enumerate() {
            writeln!(text, "int32_t show_{index}_{position}({} value);", kind_c(kind)).expect("a String writes");
        }
    }
    text.push_str("int32_t show_end(void);\nint32_t exports_call(void);\n");
    text
}

fn scalar_print_c(scalar: Scalar, expression: &str) -> String {
    match scalar {
        Scalar::Unsigned(128) => format!("print_u128({expression});"),
        Scalar::Unsigned(_) => format!("print_unsigned((unsigned long long)({expression}));"),
        Scalar::Signed(_) => format!("print_signed((long long)({expression}));"),
        Scalar::F32 => format!("print_f32({expression});"),
        Scalar::F64 => format!("print_f64({expression});"),
    }
}

fn field_print_c(field: &Field, expression: &str) -> String {
    match field {
        Field::Scalar(scalar) => scalar_print_c(*scalar, expression),
        Field::Array(scalar, count) => (0..*count)
            .map(|item| scalar_print_c(*scalar, &format!("{expression}[{item}]")))
            .collect::<Vec<_>>()
            .join(" "),
        Field::Record(index) => format!("print_record{index}({expression});"),
    }
}

fn kind_print_c(kind: &Kind, expression: &str) -> String {
    match kind {
        Kind::Record(index) => format!("print_record{index}({expression});"),
        Kind::U128 => format!("print_u128({expression});"),
        Kind::F32x4 => format!("print_f32x4({expression});"),
    }
}

/// The C callees: each prints its name and every argument it received, then returns its drawn value; each
/// echo prints the value passed back.
fn c_callees(case: &Case) -> String {
    let mut text = c_declarations(case);
    text.push_str(C_PRINTERS);
    for (index, record) in case.records.iter().enumerate() {
        writeln!(text, "static void print_record{index}(Record{index} value) {{").expect("a String writes");
        for (position, field) in record.fields.iter().enumerate() {
            writeln!(text, "    {}", field_print_c(field, &format!("value.field_{position}")))
                .expect("a String writes");
        }
        text.push_str("}\n\n");
    }
    for (index, call) in case.calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .parameters
            .iter()
            .enumerate()
            .map(|(position, kind)| format!("{} p{position}", kind_c(kind)))
            .collect();
        let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
        let result = kind_c(&call.result);
        writeln!(text, "{result} callee_{index}({parameters}) {{\n    printf(\"callee_{index}\");")
            .expect("a String writes");
        for (position, kind) in call.parameters.iter().enumerate() {
            writeln!(text, "    {}", kind_print_c(kind, &format!("p{position}"))).expect("a String writes");
        }
        writeln!(text, "    printf(\"\\n\");\n    return {};\n}}\n", value_typed_c(&call.result, &call.returned))
            .expect("a String writes");
        writeln!(
            text,
            "int32_t echo_{index}({result} value) {{\n    printf(\"echo_{index}\");\n    {}\n    printf(\"\\n\");\n    return 0;\n}}\n",
            kind_print_c(&call.result, "value")
        )
        .expect("a String writes");
        writeln!(text, "int32_t show_begin_{index}(void) {{\n    printf(\"export_{index}\");\n    return 0;\n}}\n")
            .expect("a String writes");
        for (position, kind) in call.parameters.iter().enumerate() {
            writeln!(
                text,
                "int32_t show_{index}_{position}({} value) {{\n    {}\n    return 0;\n}}\n",
                kind_c(kind),
                kind_print_c(kind, "value")
            )
            .expect("a String writes");
        }
    }
    text.push_str("int32_t show_end(void) {\n    printf(\"\\n\");\n    return 0;\n}\n\n");
    text.push_str("int32_t exports_call(void) {\n");
    for (index, call) in case.calls.iter().enumerate() {
        let arguments: Vec<String> = call
            .parameters
            .iter()
            .zip(&call.export_arguments)
            .map(|(kind, argument)| value_typed_c(kind, argument))
            .collect();
        let result = kind_c(&call.result);
        writeln!(text, "    {result} exported_{index} = export_{index}({});", arguments.join(", "))
            .expect("a String writes");
        writeln!(text, "    echo_{index}(exported_{index});").expect("a String writes");
    }
    text.push_str("    return 0;\n}\n");
    text
}

/// The C twin of the nya program's exports: each shows what it received through the same C functions, then returns
/// its drawn value.
fn c_exports(case: &Case) -> String {
    let mut text = c_declarations(case);
    for (index, call) in case.calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .parameters
            .iter()
            .enumerate()
            .map(|(position, kind)| format!("{} p{position}", kind_c(kind)))
            .collect();
        let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
        writeln!(text, "\n{} export_{index}({parameters}) {{\n    show_begin_{index}();", kind_c(&call.result))
            .expect("a String writes");
        for position in 0..call.parameters.len() {
            writeln!(text, "    show_{index}_{position}(p{position});").expect("a String writes");
        }
        writeln!(text, "    show_end();\n    return {};\n}}", value_typed_c(&call.result, &call.export_returned))
            .expect("a String writes");
    }
    text
}

/// The C twin of the nya program's `main`, making its calls in its order.
fn c_caller(case: &Case) -> String {
    let mut text = c_declarations(case);
    text.push_str("\nint main(void) {\n");
    for (index, call) in case.calls.iter().enumerate() {
        let arguments: Vec<String> =
            call.parameters.iter().zip(&call.arguments).map(|(kind, argument)| value_typed_c(kind, argument)).collect();
        let result = kind_c(&call.result);
        writeln!(text, "    {result} returned_{index} = callee_{index}({});", arguments.join(", "))
            .expect("a String writes");
        writeln!(text, "    echo_{index}(returned_{index});").expect("a String writes");
    }
    text.push_str("    exports_call();\n    return 0;\n}\n");
    text
}

/// What the callees print for the calls: each callee's arguments as received, then the value passed back.
fn expected_output(case: &Case) -> String {
    let mut text = String::new();
    for (index, call) in case.calls.iter().enumerate() {
        write!(text, "callee_{index}").expect("a String writes");
        call.arguments.iter().for_each(|argument| value_expected(argument, &mut text));
        write!(text, "\necho_{index}").expect("a String writes");
        value_expected(&call.returned, &mut text);
        text.push('\n');
    }
    for (index, call) in case.calls.iter().enumerate() {
        write!(text, "export_{index}").expect("a String writes");
        call.export_arguments.iter().for_each(|argument| value_expected(argument, &mut text));
        write!(text, "\necho_{index}").expect("a String writes");
        value_expected(&call.export_returned, &mut text);
        text.push('\n');
    }
    text
}

fn output_run(platform: &Platform, program: &Path, directory: &Path) -> Result<String, String> {
    let stdout = process_run(platform, program, &[], directory)?.succeeded(program)?;
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn write(platform: &Platform, path: &Path, text: &str) -> Result<(), String> {
    platform.files.write(path, text.as_bytes()).map_err(|error| format!("{} does not write: {error}", path.display()))
}

fn aggregate_case(platform: &Platform, directory: &Path, seed: Seed) -> Result<(), String> {
    let case = case_draw(seed);
    let compiler = Path::new(if case.clang { CLANG } else { SYSTEM_CC });
    let expected = expected_output(&case);
    let source_path = directory.join(SOURCE_NAME);
    let callee_path = directory.join(CALLEE_NAME);
    let caller_path = directory.join(CALLER_NAME);
    write(platform, &source_path, &nya_program(&case))?;
    write(platform, &callee_path, &c_callees(&case))?;
    write(platform, &caller_path, &c_caller(&case))?;
    let exports_path = directory.join(EXPORTS_NAME);
    write(platform, &exports_path, &c_exports(&case))?;
    let c_caller_path = directory.join(C_CALLER_NAME);
    c_link(platform, compiler, &[&callee_path, &exports_path, &caller_path], &c_caller_path, directory)?;
    let c_output = output_run(platform, &c_caller_path, directory)?;
    if c_output != expected {
        return Err(format!("the C caller printed {c_output:?}, the expected {expected:?}"));
    }
    let object_path = directory.join(OBJECT_NAME);
    object_build(platform, &source_path, None, &object_path)?;
    let nya_caller_path = directory.join(NYA_CALLER_NAME);
    c_link(platform, compiler, &[&callee_path, &object_path], &nya_caller_path, directory)?;
    let nya_output = output_run(platform, &nya_caller_path, directory)?;
    if nya_output != c_output {
        return Err(format!("the nya caller printed {nya_output:?}, the C caller {c_output:?}"));
    }
    Ok(())
}

#[test]
fn r303_aggregate_c_signatures_agree_with_c_both_ways() {
    let platform = Platform::real();
    let directory: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_abi").join("aggregate");
    let test = SeededTest {
        target: "c_abi",
        name: "r303_aggregate_c_signatures_agree_with_c_both_ways",
        seeds_full: 200,
        seeds_nightly: 0,
    };
    seeded_run(&test, |seed| aggregate_case(&platform, &directory, seed));
}

const HALF_SOURCE: &str = "scope main;

@c_import const half_make: fn() -> f16;
@c_import const half_show: fn(first: f16, scale: f32, second: f16, wide: f64, third: f16) -> f16;
@c_import const half_echo: fn(value: f16) -> s32;

const main := fn() {
    let made := half_make();
    let returned := half_show(made, 2.5, made, -0.25, made);
    let echoed := half_echo(returned);
};
";

/// The C callees of the `f16` case: `half_make` returns 1.5, `half_show` prints what it received and returns -5.0, and
/// `half_echo` prints the value nya passed back, each `_Float16` as its bits.
const HALF_CALLEES: &str = "#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\n\
static _Float16 half_from(uint16_t bits) { _Float16 value; memcpy(&value, &bits, 2); return value; }\n\
static void print_half(_Float16 value) { uint16_t bits; memcpy(&bits, &value, 2); printf(\" %04x\", bits); }\n\
static void print_f32(float value) { uint32_t bits; memcpy(&bits, &value, 4); printf(\" %08x\", bits); }\n\
static void print_f64(double value) { uint64_t bits; memcpy(&bits, &value, 8); printf(\" %016llx\", (unsigned long long)bits); }\n\n\
_Float16 half_make(void) { return half_from(0x3e00); }\n\n\
_Float16 half_show(_Float16 first, float scale, _Float16 second, double wide, _Float16 third) {\n    \
printf(\"half_show\");\n    print_half(first);\n    print_f32(scale);\n    print_half(second);\n    print_f64(wide);\n    \
print_half(third);\n    printf(\"\\n\");\n    return half_from(0xc500);\n}\n\n\
int32_t half_echo(_Float16 value) {\n    printf(\"half_echo\");\n    print_half(value);\n    printf(\"\\n\");\n    return 0;\n}\n";

#[test]
fn r303_f16_crosses_as_float16_on_the_host() {
    let platform = Platform::real();
    let directory: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_abi").join("half");
    let source_path = directory.join(SOURCE_NAME);
    let callee_path = directory.join(CALLEE_NAME);
    let object_path = directory.join(OBJECT_NAME);
    let caller_path = directory.join(NYA_CALLER_NAME);
    write(&platform, &source_path, HALF_SOURCE).expect("the program writes");
    write(&platform, &callee_path, HALF_CALLEES).expect("the callees write");
    object_build(&platform, &source_path, None, &object_path).expect("the f16 program builds to an object");
    c_link(&platform, Path::new(CLANG), &[&callee_path, &object_path], &caller_path, &directory)
        .expect("the object links with the callees");
    let output = output_run(&platform, &caller_path, &directory).expect("the caller runs");
    assert_eq!(
        output, "half_show 3e00 40200000 3e00 bfd0000000000000 3e00\nhalf_echo c500\n",
        "each f16 crosses as _Float16 among f32 and f64 arguments, and back as the result"
    );
}
