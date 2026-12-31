//! `nya_native::c_abi` against the pinned clang's own output, R-303: seeded signatures over scalars, vectors and nested
//! structs and unions with arrays, bit-fields and alignment of records and of fields, classified for every target row
//! of R-012 and compared, parameter by parameter, with the LLVM declaration clang writes for the same C declaration
//! there. The layouts given are computed here by C's rules, so clang's layouts are checked against them too.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};

use fuzz::differential::clang_version_check;
use harness::sim::{Platform, ProcessCommand, Random, Seed, SeededTest, seeded_run};
use nya_native::c_abi::{
    CCalls, CField, CSignature, CSignatures, CType, CTypeKind, NONE, Part, PartExtension, PartKind, Passing,
    PassingKind,
};

/// A target row of R-012, `wasm64` standing for the web, and what its C differs in.
pub(super) struct Target {
    pub(super) triple: &'static str,
    /// What the row's C is compiled with beside the triple.
    pub(super) flags: &'static [&'static str],
    /// Whether clang has `_Float16` there.
    pub(super) has_half: bool,
    /// Whether a bit-field of another type's size starts a unit of its own, Microsoft's layout.
    splits_bit_fields: bool,
    long_double_bytes: u32,
}

const fn target(triple: &'static str) -> Target {
    Target { triple, flags: &[], has_half: true, splits_bit_fields: false, long_double_bytes: 16 }
}

pub(super) const TARGETS: [Target; 12] = [
    target("x86_64-unknown-linux-gnu"),
    target("aarch64-unknown-linux-gnu"),
    target("riscv64-unknown-linux-gnu"),
    target("x86_64-unknown-none-elf"),
    target("aarch64-unknown-none-elf"),
    // RV64GC with `lp64d` as on every other row, where clang's driver would take `lp64`.
    Target { flags: &["-march=rv64gc", "-mabi=lp64d"], ..target("riscv64-unknown-none-elf") },
    target("x86_64-linux-android"),
    target("aarch64-linux-android"),
    target("riscv64-linux-android"),
    Target { splits_bit_fields: true, ..target("x86_64-pc-windows-gnu") },
    Target { splits_bit_fields: true, long_double_bytes: 8, ..target("aarch64-pc-windows-gnu") },
    Target { has_half: false, ..target("wasm64-unknown-unknown") },
];
/// Wide cases and few seeds: a case costs one clang process per target row, whatever it holds.
const RECORDS_PER_CASE: u64 = 60;
const SIGNATURES_PER_CASE: usize = 360;
const FIELDS_MAX: u64 = 6;
const PARAMETERS_MAX: u64 = 9;
/// The largest record drawn: past the 64 bytes of `aarch64`'s largest homogeneous aggregate.
const RECORD_BYTES_MAX: u64 = 80;
/// C's spelling of each scalar with its row of the table.
const SCALARS: [(&str, CTypeKind, u32); 17] = [
    ("void", CTypeKind::Void, 0),
    ("_Bool", CTypeKind::Bool, 1),
    ("unsigned char", CTypeKind::Unsigned, 1),
    ("unsigned short", CTypeKind::Unsigned, 2),
    ("unsigned", CTypeKind::Unsigned, 4),
    ("unsigned long long", CTypeKind::Unsigned, 8),
    ("unsigned __int128", CTypeKind::Unsigned, 16),
    ("signed char", CTypeKind::Signed, 1),
    ("short", CTypeKind::Signed, 2),
    ("int", CTypeKind::Signed, 4),
    ("long long", CTypeKind::Signed, 8),
    ("__int128", CTypeKind::Signed, 16),
    ("float", CTypeKind::Float, 4),
    ("double", CTypeKind::Float, 8),
    ("void *", CTypeKind::Pointer, 8),
    ("_Float16", CTypeKind::Float, 2),
    ("long double", CTypeKind::LongDouble, 16),
];
/// The first of the four unsigned types a bit-field is drawn of, `unsigned char` to `unsigned long long`.
const UNSIGNED_CHAR: u32 = 2;
const VOID: u32 = 0;
pub(super) const FLOAT: u32 = 12;
const HALF: u32 = 15;
const LONG_DOUBLE: u32 = 16;
/// The vectors, whose rows follow the scalars': C's name, the row of the lanes' type, the lanes and the size. Each
/// target passes some of them as another type or in memory.
const VECTORS: [Vector; 9] = [
    vector("F32x4", FLOAT, 4, 16),
    vector("F32x3", FLOAT, 3, 16),
    vector("F32x2", FLOAT, 2, 8),
    vector("U8x2", UNSIGNED_CHAR, 2, 2),
    vector("U8x4", UNSIGNED_CHAR, 4, 4),
    vector("U32x2", UNSIGNED_CHAR + 2, 2, 8),
    vector("U32x3", UNSIGNED_CHAR + 2, 3, 16),
    vector("F64x4", FLOAT + 1, 4, 32),
    vector("F16x4", HALF, 4, 8),
];
/// The first row of a record.
const RECORDS_START: u32 = (SCALARS.len() + VECTORS.len()) as u32;

struct Vector {
    name: &'static str,
    lane: u32,
    lanes: u32,
    size_bytes: u32,
}

const fn vector(name: &'static str, lane: u32, lanes: u32, size_bytes: u32) -> Vector {
    Vector { name, lane, lanes, size_bytes }
}

/// The table's types with C's name for each row, and the C that declares them. A `long double` holds its value in 10 of
/// its 16 bytes on `x86_64`.
pub(super) struct Case {
    pub(super) signatures: CSignatures,
    pub(super) names: Vec<String>,
    pub(super) source: String,
    pub(super) long_double_value_bytes: u64,
}

impl Case {
    /// The scalars and vectors alone. A target without `_Float16` holds a second `float` in its row.
    pub(super) fn without_records(target: &Target) -> Self {
        let is_extended = target.triple.starts_with("x86_64") && !target.triple.contains("android");
        let mut case = Self {
            signatures: CSignatures::default(),
            names: Vec::new(),
            source: String::new(),
            long_double_value_bytes: if is_extended { 10 } else { target.long_double_bytes.into() },
        };
        let mut scalars = SCALARS;
        if !target.has_half {
            scalars[HALF as usize] = SCALARS[FLOAT as usize];
        }
        scalars[LONG_DOUBLE as usize].2 = target.long_double_bytes;
        for (name, kind, bytes) in scalars {
            let row = CType { kind, align_bytes: bytes, size_bytes: bytes.into(), first: 0, count: 0 };
            case.signatures.types.push(row);
            case.names.push(name.to_owned());
        }
        for Vector { name, lane, lanes, size_bytes } in VECTORS {
            // As many bytes on a target without `_Float16`.
            let is_second_float = lane == HALF && !target.has_half;
            let lanes = if is_second_float { lanes / 2 } else { lanes };
            let row = CType {
                kind: CTypeKind::Vector,
                align_bytes: size_bytes,
                size_bytes: size_bytes.into(),
                first: lane,
                count: lanes,
            };
            case.signatures.types.push(row);
            case.names.push(name.to_owned());
            let lane = scalars[lane as usize].0;
            writeln!(case.source, "typedef {lane} {name} __attribute__((ext_vector_type({lanes})));")
                .expect("a String writes");
        }
        case
    }

    /// One record of one field, passed by one function and returned by another.
    pub(super) fn with_one_field(target: &Target, kind: CTypeKind, field: CField) -> Self {
        let mut case = Self::without_records(target);
        let align_bytes = field.align_bytes.max(case.signatures.types[field.type_id as usize].align_bytes);
        let end = field_end(&case.signatures.types, field);
        record_add(&mut case, "Record", kind, vec![field], end, align_bytes);
        signature_add(&mut case, 0, VOID, &[RECORDS_START]);
        signature_add(&mut case, 1, RECORDS_START, &[]);
        case
    }
}

/// A field `count` long, 0 for no array, and aligned by `align_bytes`, 0 for its type's, at the next place C gives it.
fn field_place(types: &[CType], type_id: u32, count: u32, align_bytes: u32, end: u64) -> CField {
    let align = align_bytes.max(types[type_id as usize].align_bytes);
    let offset = end.next_multiple_of(u64::from(align));
    CField { offset_bits: offset * 8, type_id, count, bits: NONE, align_bytes }
}

/// Draws a run of bit-fields over unsigned types of every size, and where it ends in bytes.
fn bit_fields_draw(random: &mut Random, target: &Target) -> (Vec<CField>, u64) {
    let mut fields = Vec::new();
    // The next free bit, and Microsoft's open unit, its size and its end in bits.
    let (mut bit, mut unit, mut unit_end) = (0_u64, 0_u64, 0_u64);
    for _ in 0..1 + random.below(FIELDS_MAX) {
        let type_id = UNSIGNED_CHAR + random.below(4) as u32;
        let size = u64::from(SCALARS[type_id as usize].2) * 8;
        let bits = 1 + random.below(size);
        if target.splits_bit_fields {
            if unit != size || bit + bits > unit_end {
                bit = unit_end.next_multiple_of(size);
                (unit, unit_end) = (size, bit + size);
            }
        } else if bit % size + bits > size {
            bit = bit.next_multiple_of(size);
        }
        fields.push(CField { offset_bits: bit, type_id, count: 0, bits: bits as u32, align_bytes: 0 });
        bit += bits;
    }
    (fields, bit.max(unit_end).div_ceil(8))
}

fn field_end(types: &[CType], field: CField) -> u64 {
    field.offset_bits / 8 + types[field.type_id as usize].size_bytes * u64::from(field.count.max(1))
}

/// Draws a record over the rows before it and declares it as `name`: float-only half the time, since floats alone make
/// a homogeneous aggregate, or a run of bit-fields.
fn record_draw(random: &mut Random, target: &Target, case: &mut Case, name: &str) {
    let types = &case.signatures.types;
    let floats = random.happens(500);
    let is_union = random.happens(200);
    let mut fields: Vec<CField> = Vec::new();
    let mut end = 0;
    if random.happens(100) {
        (fields, end) = bit_fields_draw(random, target);
    } else {
        for _ in 0..1 + random.below(FIELDS_MAX) {
            let records = u64::from(RECORDS_START)..types.len() as u64;
            let type_id = match random.below(4) {
                0 if !records.is_empty() => (records.start + random.below(records.end - records.start)) as u32,
                _ if floats => FLOAT + u32::from(random.happens(300)),
                _ => 1 + random.below(u64::from(RECORDS_START) - 1) as u32,
            };
            let count = if random.happens(250) { 1 + random.below(4) as u32 } else { 0 };
            let align = types[type_id as usize].align_bytes;
            let align_bytes = if align < 16 && random.happens(80) { align * 2 } else { 0 };
            let field = field_place(types, type_id, count, align_bytes, if is_union { 0 } else { end });
            if field_end(types, field) <= RECORD_BYTES_MAX && types[type_id as usize].align_bytes <= 16 {
                end = end.max(field_end(types, field));
                fields.push(field);
            }
        }
    }
    if fields.is_empty() {
        fields.push(field_place(types, FLOAT, 0, 0, 0));
        end = 4;
    }
    let is_union = is_union && fields.iter().all(|field| field.bits == NONE);
    let natural = |field: &CField| field.align_bytes.max(types[field.type_id as usize].align_bytes);
    let natural = fields.iter().map(natural).max().unwrap_or(1);
    let align_bytes = if natural < 16 && random.happens(100) { natural * 2 } else { natural };
    let kind = if is_union { CTypeKind::Union } else { CTypeKind::Record };
    record_add(case, name, kind, fields, end, align_bytes);
}

/// Adds a record of `fields` whose last byte lies before `end` and that is aligned to `align_bytes`, and C's
/// declaration of it.
fn record_add(case: &mut Case, name: &str, kind: CTypeKind, fields: Vec<CField>, end: u64, align_bytes: u32) {
    let types = &case.signatures.types;
    let natural = |field: &CField| field.align_bytes.max(types[field.type_id as usize].align_bytes);
    let natural = fields.iter().map(natural).max().unwrap_or(1);
    let size_bytes = end.next_multiple_of(u64::from(align_bytes));
    let keyword = if kind == CTypeKind::Union { "union" } else { "struct" };
    let align = if align_bytes > natural { format!("__attribute__((aligned({align_bytes}))) ") } else { String::new() };
    writeln!(case.source, "typedef {keyword} {align}{{").expect("a String writes");
    for (index, field) in fields.iter().enumerate() {
        let array = if field.count > 0 { format!("[{}]", field.count) } else { String::new() };
        let bits = if field.bits == NONE { String::new() } else { format!(" : {}", field.bits) };
        let align = if field.align_bytes > 0 { format!("_Alignas({}) ", field.align_bytes) } else { String::new() };
        writeln!(case.source, "    {align}{} field_{index}{array}{bits};", case.names[field.type_id as usize])
            .expect("a String writes");
    }
    writeln!(case.source, "}} {name};\n_Static_assert(sizeof({name}) == {size_bytes}, \"size\");")
        .expect("a String writes");
    let first = case.signatures.fields.len() as u32;
    let count = fields.len() as u32;
    case.signatures.fields.extend(fields);
    case.signatures.types.push(CType { kind, align_bytes, size_bytes, first, count });
    case.names.push(name.to_owned());
}

pub(super) fn case_draw(seed: Seed, target: &Target) -> Case {
    let mut random = Random::from_seed(seed);
    let mut case = Case::without_records(target);
    for index in 0..RECORDS_PER_CASE {
        record_draw(&mut random, target, &mut case, &format!("Record{index}"));
    }
    let rows = case.signatures.types.len() as u64;
    let type_draw = |random: &mut Random, first: u64| {
        // Half the values are records, the rows after the scalars.
        let records = u64::from(RECORDS_START);
        if random.happens(500) { records + random.below(rows - records) } else { first + random.below(rows - first) }
    };
    for index in 0..SIGNATURES_PER_CASE {
        let result = type_draw(&mut random, 0) as u32;
        let parameters: Vec<u32> =
            (0..random.below(PARAMETERS_MAX + 1)).map(|_| type_draw(&mut random, 1) as u32).collect();
        signature_add(&mut case, index, result, &parameters);
    }
    case
}

/// Adds a signature and the C function of it, called so that clang writes its declaration.
fn signature_add(case: &mut Case, index: usize, result: u32, parameters: &[u32]) {
    case.signatures.signatures.push(CSignature {
        result,
        parameters_start: case.signatures.parameters.len() as u32,
        parameters_count: parameters.len() as u32,
        fixed_count: NONE,
    });
    case.signatures.parameters.extend(parameters);
    let names: Vec<&str> = parameters.iter().map(|type_id| case.names[*type_id as usize].as_str()).collect();
    let list = if names.is_empty() { "void".to_owned() } else { names.join(", ") };
    let arguments: Vec<String> = names.iter().map(|name| format!("*({name} *)pointer")).collect();
    let result = &case.names[result as usize];
    writeln!(
        case.source,
        "{result} function_{index}({list});\nvoid call_{index}(void *pointer) {{ (void)function_{index}({}); }}",
        arguments.join(", ")
    )
    .expect("a String writes");
}

// ------------------------------------------------------------------------------------------------- one text of both

fn part_text(part: &Part) -> String {
    let mut text = match (part.kind, part.bits) {
        (PartKind::Integer, bits) => format!("i{bits}"),
        (PartKind::Float, 16) => "half".to_owned(),
        (PartKind::Float, 32) => "float".to_owned(),
        (PartKind::Float, 80) => "x86_fp80".to_owned(),
        (PartKind::Float, 128) => "fp128".to_owned(),
        (PartKind::Float, _) => "double".to_owned(),
        (PartKind::Pointer, _) => "ptr".to_owned(),
    };
    if part.lanes > 0 {
        text = format!("<{} x {text}>", part.lanes);
    }
    if part.count > 0 {
        text = format!("[{} x {text}]", part.count);
    }
    text
}

fn extension_text(part: &Part) -> &'static str {
    match part.extension {
        PartExtension::None => "",
        PartExtension::Zero => " zeroext",
        PartExtension::Sign => " signext",
    }
}

/// A signature as its LLVM result and arguments, each a type and the attributes that decide where it lies.
fn signature_text(calls: &CCalls, index: usize) -> Vec<String> {
    let result = calls.result(index);
    let parts = calls.parts(result);
    let mut texts = match (result.kind, parts) {
        (PassingKind::Ignore, _) => vec!["void".to_owned()],
        (PassingKind::Direct, [part]) => vec![format!("{}{}", part_text(part), extension_text(part))],
        (PassingKind::Direct, _) => vec![parts.iter().map(part_text).collect::<Vec<_>>().join(", ")],
        (PassingKind::Indirect, _) => vec!["void".to_owned(), format!("ptr sret align {}", result.align_bytes)],
    };
    for parameter in calls.parameters(index) {
        texts.extend(parameter_texts(calls, *parameter));
    }
    texts
}

fn parameter_texts(calls: &CCalls, parameter: Passing) -> Vec<String> {
    let align =
        if parameter.align_bytes > 0 { format!(" alignstack({})", parameter.align_bytes) } else { String::new() };
    match parameter.kind {
        PassingKind::Ignore => Vec::new(),
        PassingKind::Direct => calls
            .parts(parameter)
            .iter()
            .map(|part| format!("{}{}{align}", part_text(part), extension_text(part)))
            .collect(),
        PassingKind::Indirect if parameter.is_by_value => {
            vec![format!("ptr byval align {}", parameter.align_bytes)]
        }
        PassingKind::Indirect => vec![format!("ptr align {}", parameter.align_bytes)],
    }
}

/// `text` split at the commas outside every bracket.
pub(super) fn top_level_split(text: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0_i32, 0);
    let mut parts = Vec::new();
    for (index, character) in text.char_indices() {
        match character {
            '(' | '[' | '<' | '{' => depth += 1,
            ')' | ']' | '>' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// The LLVM type `text` starts with, a name replaced by its struct, a one-element struct by its element and clang's
/// `i1` by the byte of a `_Bool`, and what follows it.
pub(super) fn type_split<'text>(text: &'text str, structs: &BTreeMap<&str, &str>) -> (String, &'text str) {
    let mut depth = 0_i32;
    let end = text
        .char_indices()
        .find(|(_, character)| {
            match character {
                '[' | '<' | '{' => depth += 1,
                ']' | '>' | '}' => depth -= 1,
                _ => {}
            }
            depth == 0 && character.is_whitespace()
        })
        .map_or(text.len(), |(index, _)| index);
    let (written, rest) = text.split_at(end);
    let resolved = structs.get(written).copied().unwrap_or(written);
    let elements = resolved.strip_prefix("{ ").and_then(|inner| inner.strip_suffix(" }")).map(top_level_split);
    let resolved = match elements.as_deref() {
        Some([element]) => *element,
        _ => resolved,
    };
    (if resolved == "i1" { "i8".to_owned() } else { resolved.to_owned() }, rest)
}

/// The scalars and vectors of a result's LLVM type in order, which LLVM returns in registers alike however they nest.
pub(super) fn result_leaves(text: &str, structs: &BTreeMap<&str, &str>) -> Vec<String> {
    let (resolved, _) = type_split(text, structs);
    if let Some(elements) = resolved.strip_prefix("{ ").and_then(|inner| inner.strip_suffix(" }")) {
        return top_level_split(elements).into_iter().flat_map(|element| result_leaves(element, structs)).collect();
    }
    if let Some((count, element)) =
        resolved.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')).and_then(|inner| inner.split_once(" x "))
    {
        let leaves = result_leaves(element, structs);
        let length: usize = count.parse().expect("an array's length");
        return (0..length).flat_map(|_| leaves.clone()).collect();
    }
    // A record of one record is that one's name.
    if structs.contains_key(resolved.as_str()) { result_leaves(&resolved, structs) } else { vec![resolved] }
}

/// The bytes of the ` align <n>` among a parameter's attributes, 0 without one.
pub(super) fn align_of(attributes: &str) -> u32 {
    let digits = attributes.split(" align ").nth(1).unwrap_or("0");
    digits.split(|character: char| !character.is_ascii_digit()).next().unwrap_or_default().parse().unwrap_or(0)
}

/// What clang's IR declares each `function_<n>` as, in `signature_text`'s form.
fn clang_texts(ir: &str) -> BTreeMap<usize, Vec<String>> {
    let structs: BTreeMap<&str, &str> = ir.lines().filter_map(|line| line.split_once(" = type ")).collect();
    let extension = |attributes: &str| {
        ["zeroext", "signext"]
            .into_iter()
            .find(|name| attributes.split_whitespace().any(|word| word == *name))
            .map_or(String::new(), |name| format!(" {name}"))
    };
    let mut texts = BTreeMap::new();
    for line in ir.lines().filter(|line| line.starts_with("declare ")) {
        let Some((head, rest)) = line.split_once(" @function_") else { continue };
        let (index, rest) = rest.split_once('(').expect("a declaration has parameters");
        let mut depth = 1_i32;
        let end = rest
            .char_indices()
            .find(|(_, character)| {
                depth += i32::from(*character == '(') - i32::from(*character == ')');
                depth == 0
            })
            .map_or(rest.len(), |(index, _)| index);
        // The attributes of a result stand before its type.
        let words = head.trim_start_matches("declare ").trim_start_matches("dso_local ");
        let mut type_start = words;
        while let Some(rest) = ["zeroext ", "signext ", "noundef ", "dllimport "]
            .into_iter()
            .find_map(|attribute| type_start.strip_prefix(attribute))
        {
            type_start = rest;
        }
        let mut text = vec![format!("{}{}", result_leaves(type_start, &structs).join(", "), extension(words))];
        for parameter in top_level_split(&rest[..end]) {
            let (parameter_type, attributes) = type_split(parameter, &structs);
            let mut shown = parameter_type;
            if attributes.contains(" sret(") {
                write!(shown, " sret align {}", align_of(attributes)).expect("a String writes");
            } else if attributes.contains(" byval(") {
                write!(shown, " byval align {}", align_of(attributes)).expect("a String writes");
            } else if attributes.contains(" align ") {
                write!(shown, " align {}", align_of(attributes)).expect("a String writes");
            } else {
                shown.push_str(&extension(attributes));
                if let Some((_, rest)) = attributes.split_once(" alignstack(") {
                    let bytes = rest.split(')').next().unwrap_or_default();
                    write!(shown, " alignstack({bytes})").expect("a String writes");
                }
            }
            text.push(shown);
        }
        texts.insert(index.parse().expect("an index"), text);
    }
    texts
}

/// The LLVM IR the pinned clang writes for `source` on `target`.
pub(super) fn clang_ir(platform: &Platform, directory: &Path, target: &Target, source: &str) -> Result<String, String> {
    let input = directory.join("signatures.c");
    platform.files.write(&input, source.as_bytes()).map_err(|error| format!("the C source: {error}"))?;
    let triple = target.triple;
    let triple_flag = format!("--target={triple}");
    let words = ["-S", "-emit-llvm", "-O0", "-std=c17", "-ffreestanding", "-w", &triple_flag];
    let words = words.iter().chain(target.flags).chain(&["signatures.c", "-o", "-"]);
    let words: Vec<String> = words.map(|word| (*word).to_owned()).collect();
    let command = ProcessCommand {
        program: PathBuf::from(fuzz::differential::CLANG),
        arguments: words,
        directory: Some(directory.to_path_buf()),
        // Nix's compiler wrapper otherwise adds the host's hardening to every target.
        environment: vec![("NIX_HARDENING_ENABLE".to_owned(), String::new())],
    };
    let output = platform.processes.run(&command).map_err(|error| format!("clang did not run: {error}"))?;
    if output.code != Some(0) {
        return Err(format!("clang on {triple}: {}", String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Fails at the first signature clang declares otherwise than its classification says, on any target.
fn case_check(platform: &Platform, seed: Seed) -> Result<(), String> {
    for target in &TARGETS {
        let (triple, case) = (target.triple, case_draw(seed, target));
        let directory =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_abi_classifier").join(seed.0.to_string()).join(triple);
        let declared = clang_texts(&clang_ir(platform, &directory, target, &case.source)?);
        let calls = case.signatures.classify(triple).map_err(|error| format!("{triple}: {error}\n{}", case.source))?;
        for index in 0..case.signatures.signatures.len() {
            let given = signature_text(&calls, index);
            let expected = declared.get(&index).ok_or_else(|| format!("clang declares no function_{index}"))?;
            if given != *expected {
                return Err(format!(
                    "{triple}, function_{index}: classified {given:?}, clang declares {expected:?}\n{}",
                    case.source
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn every_generated_signature_is_classified_as_clang_declares_it() {
    let platform = Platform::real();
    clang_version_check(&platform).expect("the pinned clang");
    let test = SeededTest {
        target: "c_abi",
        name: "classifier::every_generated_signature_is_classified_as_clang_declares_it",
        seeds_full: 4,
    };
    seeded_run(&test, |seed| case_check(&platform, seed));
}

/// Whether a field of the type, at any depth, lies in `bytes` of it.
fn holds_field(signatures: &CSignatures, type_id: u32, bytes: Range<u64>) -> bool {
    let row_type = signatures.types[type_id as usize];
    if !matches!(row_type.kind, CTypeKind::Record | CTypeKind::Union) {
        return bytes.start < row_type.size_bytes && bytes.start < bytes.end;
    }
    signatures.fields[row_type.first as usize..][..row_type.count as usize].iter().any(|field| {
        let size = signatures.types[field.type_id as usize].size_bytes;
        (0..u64::from(field.count.max(1))).any(|index| {
            let start = field.offset_bits / 8 + index * size;
            let inside = bytes.start.saturating_sub(start)..bytes.end.saturating_sub(start);
            holds_field(signatures, field.type_id, inside)
        })
    })
}

/// Whether two classifications of one type put every byte of its fields at the same place. They are equal but for
/// lanes of padding in an eightbyte: clang's System V rows give a `float[1]` before padding as `<2 x float>` and a
/// `float` there as `float`, which one vector register carries alike.
fn crosses_alike(
    target: &Target,
    signatures: &CSignatures,
    type_id: u32,
    (left_calls, left): (&CCalls, Passing),
    (right_calls, right): (&CCalls, Passing),
) -> bool {
    let (left_parts, right_parts) = (left_calls.parts(left), right_calls.parts(right));
    let is_same_form = left.kind == right.kind
        && left.align_bytes == right.align_bytes
        && left.is_by_value == right.is_by_value
        && left_parts.len() == right_parts.len();
    is_same_form
        && left_parts.iter().zip(right_parts).all(|(left, right)| {
            let end = |part: &Part| part.offset_bytes + u64::from(part.bits / 8 * part.lanes.max(1));
            let is_padding_lane = (left.kind, right.kind) == (PartKind::Float, PartKind::Float)
                && target.triple.starts_with("x86_64")
                && left.bits == right.bits
                && left.offset_bytes == right.offset_bytes
                && (left.count, right.count) == (0, 0)
                && end(left).max(end(right)) <= left.offset_bytes + 8
                && !holds_field(signatures, type_id, end(left).min(end(right))..end(left).max(end(right)));
            left == right || is_padding_lane
        })
}

/// An array field of a struct given as so many fields, as nya IR's layouts hold it, crosses alike everywhere.
#[test]
fn a_flattened_array_is_classified_as_itself() {
    let test =
        SeededTest { target: "c_abi", name: "classifier::a_flattened_array_is_classified_as_itself", seeds_full: 20 };
    seeded_run(&test, |seed| {
        for target in &TARGETS {
            let case = case_draw(seed, target);
            let mut flat = case.signatures.clone();
            flat.fields.clear();
            for row_type in &mut flat.types {
                if !matches!(row_type.kind, CTypeKind::Record | CTypeKind::Union) {
                    continue;
                }
                let fields = &case.signatures.fields[row_type.first as usize..][..row_type.count as usize];
                // The elements of an array in a union lie side by side, so only a record of them holds them.
                let is_union = row_type.kind == CTypeKind::Union;
                row_type.first = flat.fields.len() as u32;
                for field in fields {
                    if is_union || field.count == 0 {
                        flat.fields.push(*field);
                        continue;
                    }
                    let bits = case.signatures.types[field.type_id as usize].size_bytes * 8;
                    flat.fields.extend((0..u64::from(field.count)).map(|index| CField {
                        offset_bits: field.offset_bits + index * bits,
                        count: 0,
                        align_bytes: if index == 0 { field.align_bytes } else { 0 },
                        ..*field
                    }));
                }
                row_type.count = flat.fields.len() as u32 - row_type.first;
            }
            let triple = target.triple;
            let given = case.signatures.classify(triple).map_err(|error| format!("{triple}: {error}"))?;
            let flattened = flat.classify(triple).map_err(|error| format!("{triple}, flattened: {error}"))?;
            for index in 0..case.signatures.signatures.len() {
                let signature = case.signatures.signatures[index];
                let type_ids = &case.signatures.parameters[signature.parameters_start as usize..];
                let mut crossings = vec![(signature.result, given.result(index), flattened.result(index))];
                let parameters = given.parameters(index).iter().zip(flattened.parameters(index));
                crossings
                    .extend(type_ids.iter().zip(parameters).map(|(type_id, (left, right))| (*type_id, *left, *right)));
                let is_alike = |(type_id, left, right): &(u32, Passing, Passing)| {
                    crosses_alike(target, &case.signatures, *type_id, (&given, *left), (&flattened, *right))
                };
                if !crossings.iter().all(is_alike) {
                    let (left, right) = (signature_text(&given, index), signature_text(&flattened, index));
                    return Err(format!("{triple}, function_{index}: {left:?} and {right:?}\n{}", case.source));
                }
            }
        }
        Ok(())
    });
}
