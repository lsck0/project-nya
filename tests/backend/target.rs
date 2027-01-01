//! `crates/nya_native/src/target.rs`, the one description of a target, R-012: each row's pointers and alignments are
//! LLVM's, and the layouts and constants of generated types, for targets of both sizes of a pointer, are clang's.
//!
//! 1. `program_generate` draws types and one constant of each, as a tree of `Written` types and `Given` values.
//! 2. `nya_source` writes them in nya, checked for the target against the real prelude.
//! 3. `clang_check` writes them in C with what nya says of each as static assertions, which clang compiles.
//! 4. `value_expect` puts a constant's numbers and pointers where nya, and so clang, has them, and the interpreter's
//!    value holds the same bytes.

use std::fmt::Write as _;
use std::path::Path;

use frontend::database::Database;
use frontend::interpret::Value;
use frontend::lang::{CNumber, LongDouble, c_number};
use frontend::layout::{LayoutKind, TypeLayout, type_layout};
use fuzz::differential::{CLANG, process_run};
use fuzz::generate_body::{database_for, declared, named};
use harness::sim::{FileSystem, Platform, Random, RealFileSystem, Seed, files_remove};
use harness::target::{TARGETS, Target};
use nya_native::{EmitOptions, object_emit};

/// Linux on 32-bit x86, no target of R-012 yet: C aligns 8 bytes to 4 there.
static X86_LINUX: Target =
    Target { name: "x86-linux", triple: "i686-unknown-linux-gnu", align_of_8_bytes: 4, ..TARGETS[TARGETS.len() - 1] };

const PROGRAMS: u64 = 12;
const TYPES_PER_PROGRAM: usize = 40;
const MEMBERS_MAX: u64 = 5;
const ELEMENTS_MAX: u64 = 3;
/// Where the C of the proof is written, under the build's own directory.
const PROOF_DIRECTORY: &str = "target/target_proofs";

// --------------------------------------------------------------------------------------------------------- data layout

/// The bits that LLVM's data layout gives a kind of value, by the letter it stands under, `None` without an entry.
fn data_layout_bits(data_layout: &str, kind: &str, field: usize) -> Option<u32> {
    let entry = data_layout.split('-').find(|entry| entry.split(':').next() == Some(kind))?;
    entry.split(':').nth(field)?.parse().ok()
}

#[test]
fn each_row_is_what_llvm_says_of_its_triple() {
    for target in TARGETS {
        let options = EmitOptions { text: true, ..EmitOptions::default() };
        let emitted = object_emit("row", &target.options(), options, |_| Ok(())).expect("an empty module emits");
        let text = emitted.text.expect("the text was asked for");
        let (_, rest) = text.split_once("target datalayout = \"").expect("a module states its data layout");
        let (data_layout, _) = rest.split_once('"').expect("the string ends");
        assert!(data_layout.starts_with('e'), "{}: every target is little-endian", target.name);
        let pointer_bits = data_layout_bits(data_layout, "p", 1).unwrap_or(64);
        assert_eq!(pointer_bits, 8 * target.pointer_bytes(), "{}: {data_layout}", target.name);
        let wide_align_bits = data_layout_bits(data_layout, "i64", 1).expect("the triple of each row states it");
        assert_eq!(wide_align_bits, 8 * target.align_of_8_bytes, "{}: {data_layout}", target.name);
    }
}

// ---------------------------------------------------------------------------------------------------- generated types

/// A number type in both languages.
struct Number {
    nya: &'static str,
    c: &'static str,
    size: usize,
}

const NUMBERS: &[Number] = &[
    Number { nya: "u8", c: "unsigned char", size: 1 },
    Number { nya: "s16", c: "short", size: 2 },
    Number { nya: "u32", c: "unsigned int", size: 4 },
    Number { nya: "u64", c: "unsigned long long", size: 8 },
    Number { nya: "s64", c: "long long", size: 8 },
    Number { nya: "f64", c: "double", size: 8 },
    Number { nya: "u128", c: "Wide", size: 16 },
];

/// A type a field has; `Named` is one of the program's declared types, by its index.
#[derive(Clone, Copy)]
enum Written {
    Number(usize),
    Pointer,
    OptionalPointer,
    Function,
    Text,
    Numbers,
    Named(usize),
    Array { element: usize, count: u64 },
}

/// A declared type: a struct of its members, or a union with one payload for each and a variant without any.
struct Declared {
    is_union: bool,
    members: Vec<Written>,
}

/// A value of a `Written` type.
enum Given {
    Number(u64),
    Target,
    Absent,
    Function,
    Text(u64),
    Numbers(u64),
    Struct(Vec<Given>),
    Variant { index: usize, payload: Option<Box<Given>> },
    Array(Vec<Given>),
}

struct Program {
    types: Vec<Declared>,
    values: Vec<Given>,
}

fn program_generate(random: &mut Random) -> Program {
    let mut program = Program { types: Vec::new(), values: Vec::new() };
    for index in 0..TYPES_PER_PROGRAM {
        let count = 1 + random.below(MEMBERS_MAX);
        let members: Vec<Written> = (0..count).map(|_| member_draw(random, index)).collect();
        let declared = Declared { is_union: random.below(4) == 0, members };
        program.types.push(declared);
        let value = declared_value(&program.types, index, random);
        program.values.push(value);
    }
    program
}

fn member_draw(random: &mut Random, declared_count: usize) -> Written {
    let earlier = random.below(declared_count.max(1) as u64) as usize;
    match random.below(12) {
        0 => Written::Pointer,
        1 => Written::OptionalPointer,
        2 => Written::Function,
        3 => Written::Text,
        4 => Written::Numbers,
        5 if declared_count > 0 => Written::Named(earlier),
        6 if declared_count > 0 => Written::Array { element: earlier, count: 1 + random.below(ELEMENTS_MAX) },
        _ => Written::Number(random.below(NUMBERS.len() as u64) as usize),
    }
}

/// The values stay small: a type that holds another holds one of an earlier index.
fn declared_value(types: &[Declared], index: usize, random: &mut Random) -> Given {
    let declared = &types[index];
    if !declared.is_union {
        return Given::Struct(declared.members.iter().map(|&member| value_draw(types, member, random)).collect());
    }
    let variant = random.below(declared.members.len() as u64 + 1) as usize;
    let payload = declared.members.get(variant).map(|&member| Box::new(value_draw(types, member, random)));
    Given::Variant { index: variant, payload }
}

fn value_draw(types: &[Declared], written: Written, random: &mut Random) -> Given {
    match written {
        Written::Number(_) => Given::Number(1 + random.below(100)),
        Written::Pointer => Given::Target,
        Written::OptionalPointer if random.below(2) == 0 => Given::Absent,
        Written::OptionalPointer => Given::Target,
        Written::Function => Given::Function,
        Written::Text => Given::Text(1 + random.below(ELEMENTS_MAX)),
        Written::Numbers => Given::Numbers(1 + random.below(ELEMENTS_MAX)),
        Written::Named(index) => declared_value(types, index, random),
        Written::Array { element, count } => {
            Given::Array((0..count).map(|_| declared_value(types, element, random)).collect())
        }
    }
}

// ----------------------------------------------------------------------------------------------------------- in nya

const NYA_HEAD: &str = "scope main;\n\nconst number: u32 = 5;\n\n\
                        const twice := fn(value: u32) -> u32 { return value * 2; };\n\n";

impl Written {
    fn nya(self) -> String {
        match self {
            Self::Number(index) => NUMBERS[index].nya.to_owned(),
            Self::Pointer => "*u32".to_owned(),
            Self::OptionalPointer => "?*u32".to_owned(),
            Self::Function => "fn(value: u32) -> u32".to_owned(),
            Self::Text => "String".to_owned(),
            Self::Numbers => "Slice(*u16)".to_owned(),
            Self::Named(index) => format!("T{index}"),
            Self::Array { element, count } => format!("T{element}[{count}]"),
        }
    }

    /// The declaration of a C member `name` of this type.
    fn c(self, name: &str) -> String {
        match self {
            Self::Number(index) => format!("{} {name};", NUMBERS[index].c),
            Self::Pointer | Self::OptionalPointer => format!("const unsigned int *{name};"),
            Self::Function => format!("Function {name};"),
            Self::Text | Self::Numbers => format!("Slice {name};"),
            Self::Named(index) => format!("T{index} {name};"),
            Self::Array { element, count } => format!("T{element} {name}[{count}];"),
        }
    }
}

fn nya_source(program: &Program) -> String {
    let mut source = NYA_HEAD.to_owned();
    for (index, declared) in program.types.iter().enumerate() {
        let keyword = if declared.is_union { "union" } else { "struct" };
        let _ = write!(source, "const T{index} := {keyword} {{");
        for (position, member) in declared.members.iter().enumerate() {
            let _ = write!(source, " f{position}: {};", member.nya());
        }
        source.push_str(if declared.is_union { " bare; };\n" } else { " };\n" });
        let _ = write!(source, "const V{index}: T{index} = ");
        value_write(&program.values[index], &mut source);
        let _ = writeln!(source, ";\nconst S{index} := meta.size_of(T{index});\n");
    }
    source.replacen("scope main;\n", "scope main;\n\nconst meta := scope \"std/meta\";\n", 1)
}

fn value_write(value: &Given, source: &mut String) {
    let list = |values: &[Given], is_named: bool, source: &mut String| {
        source.push_str(".{ ");
        for (position, value) in values.iter().enumerate() {
            source.push_str(if position > 0 { ", " } else { "" });
            if is_named {
                let _ = write!(source, "f{position} = ");
            }
            value_write(value, source);
        }
        source.push_str(" }");
    };
    match value {
        Given::Number(number) => {
            let _ = write!(source, "{number}");
        }
        Given::Target => source.push_str("&number"),
        Given::Absent => source.push_str(".none"),
        Given::Function => source.push_str("twice"),
        Given::Text(count) => {
            let _ = write!(source, "\"{}\"", "x".repeat(*count as usize));
        }
        Given::Numbers(count) => {
            let numbers: Vec<Given> = (0..*count).map(Given::Number).collect();
            list(&numbers, false, source);
        }
        Given::Struct(values) => list(values, true, source),
        Given::Array(values) => list(values, false, source),
        Given::Variant { payload: None, .. } => source.push_str(".bare"),
        Given::Variant { index, payload: Some(payload) } => {
            let _ = write!(source, ".f{index}(");
            value_write(payload, source);
            source.push(')');
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- in C

const C_HEAD: &str = "typedef struct { _Alignas(16) unsigned char bytes[16]; } Wide;\n\
                      typedef struct { void (*code)(void); const void *environment; } Function;\n\
                      typedef struct { const void *start; __SIZE_TYPE__ count; } Slice;\n";

/// The types in C, each with nya's size, alignment and offsets of it as static assertions.
fn c_source(program: &Program, database: &Database) -> String {
    let mut source = C_HEAD.to_owned();
    for (index, declared) in program.types.iter().enumerate() {
        let layout = type_layout(database, named(database, &format!("T{index}")));
        let members: Vec<String> =
            declared.members.iter().enumerate().map(|(position, member)| member.c(&format!("f{position}"))).collect();
        let members = members.join(" ");
        let _ = match declared.is_union {
            true => writeln!(source, "typedef struct {{ unsigned char tag; union {{ {members} }} area; }} T{index};"),
            false => writeln!(source, "typedef struct {{ {members} }} T{index};"),
        };
        let mut hold = |fact: String, expected: u64| {
            let _ = writeln!(source, "_Static_assert({fact} == {expected}, \"{fact}\");");
        };
        hold(format!("sizeof(T{index})"), layout.size);
        hold(format!("_Alignof(T{index})"), u64::from(layout.align));
        if let LayoutKind::Struct { offsets } = &layout.kind {
            for (position, &offset) in offsets.iter().enumerate() {
                hold(format!("__builtin_offsetof(T{index}, f{position})"), offset);
            }
        } else if let LayoutKind::Union { payload_offset, .. } = &layout.kind {
            hold(format!("__builtin_offsetof(T{index}, area)"), *payload_offset);
        } else {
            panic!("T{index} is laid out as {:?}", layout.kind);
        }
    }
    source
}

fn clang_check(target: &Target, source: &str) {
    clang_check_in(target, "types", source);
}

/// Compiles `source` below `proof`, one directory for each test, since two may run at once.
fn clang_check_in(target: &Target, proof: &str, source: &str) {
    let platform = Platform::real();
    let checkout = platform.environment.current_directory().expect("the working directory reads");
    let directory = checkout.join(PROOF_DIRECTORY).join(proof).join(target.name);
    platform.files.write(&directory.join("types.c"), source.as_bytes()).expect("the proof is written");
    let clang = Path::new(CLANG);
    let mut words =
        ["-target", target.triple, "-std=c17", "-ffreestanding", "-fsyntax-only"].map(str::to_owned).to_vec();
    words.extend(
        target.architecture.abi().filter(|_| target.triple.starts_with("riscv")).map(|abi| format!("-mabi={abi}")),
    );
    words.push("types.c".to_owned());
    let run = process_run(&platform, clang, &words, &directory).expect("clang starts");
    if let Err(problem) = run.succeeded(clang) {
        panic!("{}: {problem}", target.name);
    }
    files_remove(platform.files.as_ref(), &directory).expect("the proof is removed");
}

// -------------------------------------------------------------------------------------------------------- the values

/// The bytes of a constant and the offsets of its pointers, as its type's layouts place them.
struct Expected<'program> {
    program: &'program Program,
    database: &'program Database,
    pointer_bytes: usize,
    bytes: Vec<u8>,
    pointers: Vec<u64>,
}

impl Expected<'_> {
    fn layout_of(&self, index: usize) -> std::sync::Arc<TypeLayout> {
        type_layout(self.database, named(self.database, &format!("T{index}")))
    }

    fn number_put(&mut self, offset: u64, bytes: &[u8]) {
        self.bytes[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
    }

    fn value_put(&mut self, written: Written, value: &Given, offset: u64) {
        match (written, value) {
            (Written::Number(index), Given::Number(number)) => {
                let Number { nya, size, .. } = NUMBERS[index];
                let bits = if nya == "f64" { (*number as f64).to_bits() } else { *number };
                self.number_put(offset, &u128::from(bits).to_le_bytes()[..size]);
            }
            (_, Given::Absent) => {}
            // The function captures nothing, so its environment is the null address.
            (_, Given::Target | Given::Function) => self.pointers.push(offset),
            (_, Given::Text(count) | Given::Numbers(count)) => {
                self.pointers.push(offset);
                let count = count.to_le_bytes();
                self.number_put(offset + self.pointer_bytes as u64, &count[..self.pointer_bytes]);
            }
            (Written::Named(index), value) => self.declared_put(index, value, offset),
            (Written::Array { element, .. }, Given::Array(values)) => {
                let size = self.layout_of(element).size;
                for (position, value) in (0..).zip(values) {
                    self.declared_put(element, value, offset + position * size);
                }
            }
            _ => panic!("a value is of its type"),
        }
    }

    fn declared_put(&mut self, index: usize, value: &Given, offset: u64) {
        let program = self.program;
        let members = &program.types[index].members;
        let layout = self.layout_of(index);
        match (&layout.kind, value) {
            (LayoutKind::Struct { offsets }, Given::Struct(values)) => {
                for ((&member, value), member_offset) in members.iter().zip(values).zip(offsets) {
                    self.value_put(member, value, offset + member_offset);
                }
            }
            (LayoutKind::Union { payload_offset, .. }, Given::Variant { index: variant, payload }) => {
                self.number_put(offset, &[u8::try_from(*variant).expect("few variants")]);
                if let Some(payload) = payload {
                    self.value_put(members[*variant], payload, offset + payload_offset);
                }
            }
            _ => panic!("a value is of its type"),
        }
    }
}

fn constant_value(database: &Database, name: &str) -> Value {
    let evaluation = database.constant_value(declared(database, name));
    evaluation.outcome.clone().unwrap_or_else(|failure| panic!("`{name}`: {failure:?}"))
}

fn values_check(target: &Target, program: &Program, database: &Database) {
    for index in 0..program.types.len() {
        let size = type_layout(database, named(database, &format!("T{index}"))).size;
        let counted = constant_value(database, &format!("S{index}"));
        assert_eq!(counted.bytes(), size.to_le_bytes(), "{}: `meta.size_of(T{index})` is a `u64`", target.name);
        let pointer_bytes = target.pointer_bytes() as usize;
        let bytes = vec![0; size as usize];
        let mut expected = Expected { program, database, pointer_bytes, bytes, pointers: Vec::new() };
        expected.declared_put(index, &program.values[index], 0);
        expected.pointers.sort_unstable();
        let value = constant_value(database, &format!("V{index}"));
        assert_eq!(value.bytes(), expected.bytes, "{}: the bytes of `V{index}`", target.name);
        let pointers = &value.objects()[0].pointers;
        let offsets: Vec<u64> = pointers.iter().map(|pointer| pointer.offset).collect();
        assert_eq!(offsets, expected.pointers, "{}: the pointers of `V{index}`", target.name);
        assert!(pointers.iter().all(|pointer| pointer.bytes == target.pointer_bytes()), "{}", target.name);
    }
}

/// `nya bind` holds every other row to clang, and reads no header for this one yet.
#[test]
fn riscv32_has_the_c_numbers_of_clang() {
    const NAMES: &[&str] = &[
        "char",
        "signed char",
        "unsigned char",
        "short",
        "unsigned short",
        "int",
        "unsigned int",
        "long",
        "unsigned long",
        "long long",
        "unsigned long long",
        "float",
        "double",
        "long double",
    ];
    let target = TARGETS.iter().find(|target| target.name == "riscv32-none").expect("a row");
    let mut source = String::new();
    for name in NAMES {
        let (size, align, is_signed) = match c_number(target, name).expect("a number type of C's") {
            CNumber::Scalar(scalar) => {
                (u64::from(scalar.bytes()), scalar.bytes(), scalar.is_signed() || scalar.is_float())
            }
            CNumber::LongDouble(LongDouble { unit, count }) => (u64::from(unit.bytes()) * count, unit.bytes(), true),
        };
        for fact in [
            format!("sizeof({name}) == {size}"),
            format!("_Alignof({name}) == {align}"),
            format!("(({name})-1 < 0) == {}", u8::from(is_signed)),
        ] {
            let _ = writeln!(source, "_Static_assert({fact}, \"{fact}\");");
        }
    }
    clang_check_in(target, "numbers", &source);
}

#[test]
fn r330_layouts_and_constants_are_clangs_on_pointers_of_4_and_of_8_bytes() {
    let read = |path: &str| RealFileSystem::new().read(Path::new(path)).expect("a file of `lib/` reads");
    let (core, meta) = (read("lib/language/core.nl"), read("lib/std/meta.nl"));
    let library: &[(&str, &[u8])] = &[("core.nl", &core), ("meta.nl", &meta)];
    let of_name = |name| Target::find(name).expect("a target of R-012");
    for target in [of_name("riscv32-none"), &X86_LINUX, of_name("x86_64-linux"), of_name("riscv64-linux")] {
        for seed in 0..PROGRAMS {
            let program = program_generate(&mut Random::from_seed(Seed(seed)));
            let source = nya_source(&program);
            let database = database_for(target, &source, library);
            let diagnostics = database.file_check_diagnostics(database.files()[0]);
            assert!(diagnostics.is_empty(), "{} {seed}: {:?}\n{source}", target.name, diagnostics[0]);
            clang_check(target, &c_source(&program, &database));
            values_check(target, &program, &database);
        }
    }
}
