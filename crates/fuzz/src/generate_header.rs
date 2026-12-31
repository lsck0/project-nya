//! A seeded generator of C headers for `nya bind`: scalars, typedefs, enums, records with bit-fields, arrays and
//! records of their own, pointers, functions and macros, every one of which clang accepts on every target of R-012; and
//! the simulated platform the tests bind on.

use std::fmt::Write as _;
use std::path::Path;

use backend::bind::CLANG_HEADERS;
use harness::sim::{Faults, FileSystem, Platform, Random, RealFileSystem, Seed};

const SCALARS: &[&str] = &[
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
    "_Bool",
    "int8_t",
    "uint16_t",
    "int32_t",
    "uint64_t",
    "size_t",
];
/// The C library's names without its headers, which a simulated file system has not.
const TYPEDEFS: &str = "typedef __INT8_TYPE__ int8_t;
typedef __UINT16_TYPE__ uint16_t;
typedef __INT32_TYPE__ int32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __SIZE_TYPE__ size_t;
typedef int aligned_up __attribute__((aligned(16)));
typedef long long aligned_down __attribute__((aligned(2)));

";
const DECLARATIONS_MAX: u64 = 24;
const FIELDS_MAX: u64 = 7;

/// A simulated platform holding clang's `stddef.h`, `stdint.h` and the headers they include.
pub fn platform_with_clang_headers() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let real = RealFileSystem::new();
    for header in real.read_dir(Path::new(CLANG_HEADERS)).expect("clang's headers list") {
        if header.file_name().is_some_and(|name| name.to_string_lossy().trim_start_matches('_').starts_with("std")) {
            let bytes = real.read(&header).expect("clang's header reads");
            platform.files.write(&header, &bytes).expect("the simulated file system writes");
        }
    }
    platform
}

/// A header of up to `DECLARATIONS_MAX` declarations.
pub fn header_random(random: &mut Random) -> String {
    let mut header = String::from(TYPEDEFS);
    let mut types: Vec<String> = Vec::new();
    for index in 0..=random.below(DECLARATIONS_MAX) {
        match random.below(8) {
            0..=2 => {
                let keyword = if random.below(4) == 0 { "union" } else { "struct" };
                let align = if random.below(8) == 0 { "__attribute__((aligned(16))) " } else { "" };
                let _ = writeln!(header, "typedef {keyword} {align}Record{index} {{");
                fields_write(random, &types, &mut header, 1);
                // One with an array without a length is no other's field.
                if keyword == "struct" && random.below(6) == 0 {
                    let _ = writeln!(header, "    {} tail[];", type_pick(random, &types));
                    let _ = writeln!(header, "}} Record{index};");
                    continue;
                }
                let _ = writeln!(header, "}} Record{index};");
                types.push(format!("Record{index}"));
            }
            3 => {
                let _ = writeln!(header, "typedef enum Choice{index} {{");
                for name in 0..=random.below(5) {
                    let value = random.below(6) as i64 - i64::from(random.below(4) == 0) * 3;
                    let _ = writeln!(header, "    CHOICE_{index}_{name} = {value},");
                }
                let _ = writeln!(header, "}} Choice{index};");
                types.push(format!("Choice{index}"));
            }
            4 => {
                let base = type_pick(random, &types);
                let _ = writeln!(header, "typedef {base} Alias{index};");
                types.push(format!("Alias{index}"));
            }
            5 => {
                let value = match random.below(4) {
                    0 => format!("{}", random.next_u64() >> random.below(64)),
                    1 => format!("(-{})", random.below(1 << 20)),
                    2 => format!("{}.5f", random.below(1000)),
                    _ => format!("\"text {}\\n\"", random.below(1000)),
                };
                let _ = writeln!(header, "#define LIMIT_{index} {value}");
            }
            _ => {
                let result = if random.below(3) == 0 { "void".to_owned() } else { parameter_type(random, &types) };
                let count = random.below(5);
                let parameters: Vec<String> = (0..count)
                    .map(|parameter| format!("{} argument{parameter}", parameter_type(random, &types)))
                    .collect();
                let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
                if random.below(4) == 0 && result == "void" {
                    let _ = writeln!(header, "static inline void function{index}({parameters}) {{}}");
                } else {
                    let _ = writeln!(header, "{result} function{index}({parameters});");
                }
            }
        }
    }
    header
}

fn type_pick(random: &mut Random, types: &[String]) -> String {
    if types.is_empty() || random.below(2) == 0 {
        SCALARS[random.below(SCALARS.len() as u64) as usize].to_owned()
    } else {
        types[random.below(types.len() as u64) as usize].clone()
    }
}

fn parameter_type(random: &mut Random, types: &[String]) -> String {
    let base = type_pick(random, types);
    match random.below(4) {
        0 => format!("const {base} *"),
        1 => format!("{base} *"),
        _ => base,
    }
}

fn fields_write(random: &mut Random, types: &[String], header: &mut String, depth: usize) {
    let indent = "    ".repeat(depth);
    for field in 0..=random.below(FIELDS_MAX) {
        let name = format!("field{depth}_{field}");
        match random.below(10) {
            0 | 1 => {
                let kind = if random.below(4) == 0 { "unsigned short" } else { "unsigned int" };
                let _ = writeln!(header, "{indent}{kind} {name} : {};", 1 + random.below(16));
            }
            2 => {
                let element = type_pick(random, types);
                let _ = writeln!(header, "{indent}{element} {name}[{}];", 1 + random.below(20));
            }
            3 => {
                let pointee = type_pick(random, types);
                let _ = writeln!(header, "{indent}const {pointee} *{name};");
            }
            4 => {
                let _ = writeln!(header, "{indent}int (*{name})(void *user, int count);");
            }
            // A typedef's own alignment, which C allows no array of.
            6 => {
                let kind = ["aligned_up", "aligned_down", "_Alignas(16) char", "_Alignas(8) int32_t"]
                    [random.below(4) as usize];
                let _ = writeln!(header, "{indent}{kind} {name};");
            }
            5 if depth < 3 => {
                let keyword = if random.below(2) == 0 { "union" } else { "struct" };
                let _ = writeln!(header, "{indent}{keyword} {{");
                // The members of an unnamed record are the outer one's, so a depth's names are its own.
                fields_write(random, types, header, depth + 1);
                let name = if random.below(2) == 0 { String::new() } else { format!(" {name}") };
                let _ = writeln!(header, "{indent}}}{name};");
                if name.is_empty() {
                    // Two unnamed records side by side would name their members alike.
                    break;
                }
            }
            _ => {
                let kind = type_pick(random, types);
                let _ = writeln!(header, "{indent}{kind} {name};");
            }
        }
    }
}
