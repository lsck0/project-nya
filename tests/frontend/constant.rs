//! Constants: every `const` evaluated at compile time, what it points into placed in read-only data, constant slice
//! literals and the interning walk, R-070, R-280, R-290. Every run time read of a constant there goes through a run
//! time index, so the whole constant must reach the executable. Programs that build run on the real platform under
//! `BUILD_DIRECTORY`, one directory per test. The canonical encoding's property test, R-289, is in
//! `tests/properties.rs`, and the seeded drivers of the `serialize_constant` and `canonical_encoding` fuzz targets in
//! `tests/fuzz/targets.rs`.
//!
//! Interning a constant's final value, R-290: one fixture per interning error, each one error at its constant naming
//! what it found, and the reads compile time code may make.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};
use serde_json::Value;

use super::check::{check_run, platform_with_std};

/// Where the tests that build write their programs, under the build's own directory.
pub const BUILD_DIRECTORY: &str = "target/frontend_tests";
const SECTION_FLAG_WRITE: u64 = 0x1;
const SECTION_FLAG_ALLOCATED: u64 = 0x2;
const SECTION_FLAG_EXECUTABLE: u64 = 0x4;
const SECTION_TYPE_NO_BITS: u32 = 8;

/// The program's directory under `BUILD_DIRECTORY`.
pub fn program_directory(name: &str) -> PathBuf {
    Path::new(BUILD_DIRECTORY).join(name)
}

/// Writes `source` as `main.nl` in the program's directory and runs `nya <command> <it> -format json` on the real
/// platform: the exit code and every event.
pub fn real_run(command: &str, name: &str, source: &[u8]) -> (u8, Vec<Value>) {
    real_run_with(command, name, source, &[])
}

/// `real_run` with `flags` after the program's path.
pub fn real_run_with(command: &str, name: &str, source: &[u8], flags: &[&str]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = program_directory(name).join("main.nl");
    platform.files.write(&path, source).expect("the program writes");
    let path_text = path.to_str().expect("the program's path is UTF-8").to_owned();
    let mut arguments = vec![command.to_owned(), path_text];
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    (code, events)
}

/// What the program wrote to standard output, its `output` events joined in order.
pub fn standard_output(events: &[Value]) -> String {
    events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect()
}

/// The diagnostic events among `events`.
pub fn diagnostics_of(events: &[Value]) -> Vec<Value> {
    events.iter().filter(|event| event["event"] == "diagnostic").cloned().collect()
}

/// Every word a diagnostic says: its message, its spans' labels, its notes and its edits.
pub fn diagnostic_text(diagnostic: &Value) -> String {
    let mut text = diagnostic["message"].as_str().unwrap_or_default().to_owned();
    let parts = [("spans", "label"), ("notes", "text"), ("edits", "text")];
    for (list, field) in parts {
        for item in diagnostic[list].as_array().into_iter().flatten() {
            if let Some(part) = item[field].as_str() {
                text.push('\n');
                text.push_str(part);
            }
        }
    }
    text
}

/// The lines every span of a diagnostic starts on.
pub fn span_lines(diagnostic: &Value) -> Vec<u64> {
    diagnostic["spans"].as_array().into_iter().flatten().filter_map(|span| span["line"].as_u64()).collect()
}

/// The primary span's line and column.
pub fn primary_position(diagnostic: &Value) -> (Option<u64>, Option<u64>) {
    let spans = diagnostic["spans"].as_array().cloned().unwrap_or_default();
    let primary = spans.iter().find(|span| span["primary"] == true).cloned().unwrap_or_default();
    (primary["line"].as_u64(), primary["column"].as_u64())
}

/// `nya build` of the program, then the executable it wrote to `out/bin/main` beside it.
pub fn executable_built(name: &str, source: &[u8]) -> Vec<u8> {
    let executable = program_directory(name).join("out/bin/main");
    let files = Platform::real().files;
    if files.exists(&executable) {
        files.remove_file(&executable).expect("the last executable is removed");
    }
    let (code, events) = real_run("build", name, source);
    assert_eq!(code, 0, "nya build of {name}: {:?}", diagnostics_of(&events));
    files.read(&executable).expect("nya build wrote the executable")
}

fn bytes_at<const N: usize>(file: &[u8], offset: u64) -> [u8; N] {
    let start = usize::try_from(offset).expect("an ELF offset fits usize");
    file.get(start..start + N).and_then(|bytes| bytes.try_into().ok()).expect("the ELF field lies inside the file")
}

/// Each section of an ELF64 little-endian file: its type, flags, file offset and size.
fn elf_sections(file: &[u8]) -> Vec<(u32, u64, u64, u64)> {
    assert_eq!(bytes_at::<4>(file, 0), *b"\x7fELF", "the executable is ELF");
    assert_eq!(bytes_at::<2>(file, 4), [2, 1], "the executable is ELF64, little endian");
    let table = u64::from_le_bytes(bytes_at(file, 0x28));
    let entry_size = u64::from(u16::from_le_bytes(bytes_at(file, 0x3a)));
    let count = u64::from(u16::from_le_bytes(bytes_at(file, 0x3c)));
    (0..count)
        .map(|index| {
            let header = table + index * entry_size;
            let kind = u32::from_le_bytes(bytes_at(file, header + 4));
            let flags = u64::from_le_bytes(bytes_at(file, header + 8));
            let offset = u64::from_le_bytes(bytes_at(file, header + 0x18));
            let size = u64::from_le_bytes(bytes_at(file, header + 0x20));
            (kind, flags, offset, size)
        })
        .collect()
}

/// `pattern` lies in an allocated section that is neither writable nor executable, and in no writable one.
pub fn read_only_data_holds(executable: &[u8], pattern: &[u8]) -> Result<(), String> {
    let sections = elf_sections(executable);
    let mut read_only = false;
    let last =
        executable.len().checked_sub(pattern.len()).ok_or_else(|| "the bytes are longer than the file".to_owned())?;
    for start in 0..=last {
        if &executable[start..start + pattern.len()] != pattern {
            continue;
        }
        let offset = start as u64;
        for &(kind, flags, section_offset, size) in &sections {
            if kind == SECTION_TYPE_NO_BITS || offset < section_offset || offset >= section_offset + size {
                continue;
            }
            if flags & SECTION_FLAG_WRITE != 0 {
                return Err(format!("the bytes {pattern:02x?} lie in a writable section at {offset:#x}"));
            }
            let executable_flag = flags & SECTION_FLAG_EXECUTABLE != 0;
            read_only |= flags & SECTION_FLAG_ALLOCATED != 0 && !executable_flag;
        }
    }
    if read_only { Ok(()) } else { Err(format!("the bytes {pattern:02x?} lie in no read-only data section")) }
}

/// The bytes of `values`, each little endian.
fn words_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn count_source(length: u64) -> Vec<u8> {
    format!(
        "scope main;

const COUNT: u64 = count_make(3);

const count_make := fn(base: u64) -> u64 {{
    let mut total: u64 = 0;
    for _ in 0..base {{
        total = total + 4;
    }}
    return total;
}};

const cells_counted := fn(cells: u8[COUNT]) -> u8[{length}] {{
    return cells;
}};
"
    )
    .into_bytes()
}

const UNUSED_TRAP_SOURCE: &[u8] = b"scope main;

const values_at := fn(values: u32[2], index: u64) -> u32 {
    return values[index];
};

const UNUSED: u32 = values_at(.{ 1, 2 }, 5);
";

const RUN_MARK_SOURCE: &[u8] = b"scope main;

const values_at := fn(values: u32[2], index: u64) -> u32 {
    return values[index];
};

const FIRST: u32 = #run values_at(.{ 1, 2 }, 0);
";

#[test]
fn r070_every_const_evaluates_at_compile_time() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &count_source(12));
    assert_eq!((code, diagnostics.len()), (0, 0), "COUNT is 12 where a type needs it: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &count_source(13));
    assert_eq!((code, diagnostics.len()), (1, 1), "u8[COUNT] is no u8[13]: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(14), "the error is at the return");
    let (_, code, diagnostics) = check_run(&platform, UNUSED_TRAP_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "an unused constant is evaluated and traps: {diagnostics:?}");
    assert!(span_lines(&diagnostics[0]).contains(&7), "the trap names the constant's call: {diagnostics:?}");
}

#[test]
fn r070_run_directive_does_not_exist() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, RUN_MARK_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "no `#run` exists: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(7), "the error is at `#run`");
}

const LETTERS_SOURCE: &[u8] = b"scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const LETTERS: Slice(*u8) = letters_make();

const letters_make := fn() -> Slice(*u8) {
    let mut letters: u8[16] = .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 };
    let mut next: u8 = 0x41;
    for index in 0..letters.count {
        letters[index] = next;
        next = next + 3;
    }
    return meta.arena().copy(letters[..]);
};

const main := fn() {
    let mut mixed: u8 = 0;
    for index in 0..LETTERS.count {
        mixed = mixed ^ LETTERS[index];
    }
    if LETTERS.count == 16 and mixed == 0x20 {
        io.println(\"letters\");
    }
};
";

#[test]
fn r070_arena_copy_in_constant_becomes_read_only_data() {
    let letters: Vec<u8> = (0..16).map(|index| 0x41 + 3 * index).collect();
    let executable = executable_built("r070_letters", LETTERS_SOURCE);
    if let Err(message) = read_only_data_holds(&executable, &letters) {
        panic!("the arena copy a constant points into: {message}");
    }
    let (code, events) = real_run("run", "r070_letters", LETTERS_SOURCE);
    assert_eq!(code, 0, "nya run: {:?}", diagnostics_of(&events));
    assert_eq!(standard_output(&events), "letters\n");
}

const MARKS_SOURCE: &[u8] = b"scope main;

const io := scope \"std/io\";

const MARKS: Slice(*u32) = .{ 0x6e796131, 0x6e796132, 0x6e796133, 0x6e796134 };

const marks_mixed := fn(marks: Slice(*u32)) -> u32 {
    let mut mixed: u32 = 0;
    for index in 0..marks.count {
        mixed = mixed ^ marks[index];
    }
    return mixed;
};

const marks_local := fn() -> u32 {
    let local: Slice(*u32) = .{ 0x6e796135, 0x6e796136 };
    return marks_mixed(local);
};

const main := fn() {
    if marks_mixed(MARKS) == 4 and marks_local() == 3 {
        io.println(\"marks\");
    }
};
";

#[test]
fn r280_constant_slice_literal_is_read_only_data() {
    let executable = executable_built("r280_marks", MARKS_SOURCE);
    let constant = words_bytes(&[0x6e79_6131, 0x6e79_6132, 0x6e79_6133, 0x6e79_6134]);
    if let Err(message) = read_only_data_holds(&executable, &constant) {
        panic!("a constant's slice literal: {message}");
    }
    let local = words_bytes(&[0x6e79_6135, 0x6e79_6136]);
    if let Err(message) = read_only_data_holds(&executable, &local) {
        panic!("a slice literal of constants inside a function: {message}");
    }
    let (code, events) = real_run("run", "r280_marks", MARKS_SOURCE);
    assert_eq!(code, 0, "nya run: {:?}", diagnostics_of(&events));
    assert_eq!(standard_output(&events), "marks\n");
}

fn slice_argument_source(parameters: &str, list: &str) -> Vec<u8> {
    format!(
        "scope main;

const count_of := fn(values: Slice(*u32)) -> u64 {{
    return values.count;
}};

const listed_count := fn({parameters}) -> u64 {{
    return count_of(.{{ {list} }});
}};
"
    )
    .into_bytes()
}

#[test]
fn r280_slice_literal_of_run_time_values_is_error_with_help() {
    let platform = platform_with_std(Seed(0));
    let constants = slice_argument_source("", "1, 2");
    let (_, code, diagnostics) = check_run(&platform, &constants);
    assert_eq!((code, diagnostics.len()), (0, 0), "a list of constants is a slice: {diagnostics:?}");
    let two = slice_argument_source("first: u32, second: u32", "first, second");
    let (_, code, diagnostics) = check_run(&platform, &two);
    assert_eq!((code, diagnostics.len()), (1, 1), "a list of run time values is no slice: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(8), "the error is at the literal");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("[..]"), "the help declares a local array and slices it: {text}");
    let one = slice_argument_source("first: u32", "first");
    let (_, code, diagnostics) = check_run(&platform, &one);
    assert_eq!((code, diagnostics.len()), (1, 1), "a list of one run time value is no slice: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(8), "the error is at the literal");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("slice.of_one(&first)"), "the help writes slice.of_one: {text}");
}

fn holder_source(pointer: &str) -> Vec<u8> {
    format!(
        "scope main;

const meta := scope \"std/meta\";

const Inner := struct {{
    cells: Slice({pointer}u32);
}};

const Holder := struct {{
    inner: Inner;
}};

const holder_make := fn() -> Holder {{
    let values: u32[2] = .{{ 7, 8 }};
    return .{{ inner = .{{ cells = meta.arena().copy(values[..]) }} }};
}};

const HOLDER: Holder = holder_make();
"
    )
    .into_bytes()
}

#[test]
fn r290_mut_pointer_reachable_from_constant_is_error_naming_field_path() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &holder_source("*"));
    assert_eq!((code, diagnostics.len()), (0, 0), "a reading pointer into the arena interns: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &holder_source("*mut "));
    assert_eq!((code, diagnostics.len()), (1, 1), "a *mut reachable from a constant: {diagnostics:?}");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("inner.cells"), "the error names the field path: {text}");
}

const POINTERS_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

const LEFT: u32[2] = .{ 1, 2 };
const RIGHT: u32[2] = .{ 1, 2 };

const same_check := fn(left: *u32, right: *u32) -> b8 {
    return meta.same(left, right);
};

const order_check := fn(left: *u32, right: *u32) -> Order {
    return meta.address_order(left, right);
};

const INSIDE_SAME: b8 = same_check(&LEFT[0], &LEFT[1]);
const INSIDE_ORDER: Order = order_check(&LEFT[0], &LEFT[1]);
";

#[test]
fn r290_pointers_into_different_allocations_neither_compare_nor_become_integers() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, POINTERS_SOURCE.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "pointers into one allocation compare: {diagnostics:?}");
    let across = [
        "const ACROSS_SAME: b8 = same_check(&LEFT[0], &RIGHT[0]);\n",
        "const ACROSS_ORDER: Order = order_check(&LEFT[1], &RIGHT[0]);\n",
        "const ADDRESS: u64 = meta.address(&LEFT[0]);\n",
    ];
    for line in across {
        let source = format!("{POINTERS_SOURCE}{line}");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{line}is a compile time error: {diagnostics:?}");
        assert!(span_lines(&diagnostics[0]).contains(&18), "the error names {line}: {diagnostics:?}");
    }
}

fn freed_source(holder: &str) -> Vec<u8> {
    format!(
        "scope main;

const local_address := fn() -> *u32 {{
    let local: u32 = 7;
    return &local;
}};

const arena_address := fn() -> *u32 {{
    let values: u32[1] = .{{ 7 }};
    return &meta.arena().copy(values[..])[0];
}};

const meta := scope \"std/meta\";

const HELD: *u32 = {holder}();
"
    )
    .into_bytes()
}

#[test]
fn r290_pointer_into_freed_allocation_is_error() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &freed_source("arena_address"));
    assert_eq!((code, diagnostics.len()), (0, 0), "a pointer into a live arena push interns: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &freed_source("local_address"));
    assert_eq!((code, diagnostics.len()), (1, 1), "a pointer into an ended stack local: {diagnostics:?}");
    assert!(span_lines(&diagnostics[0]).contains(&15), "the error is at the constant: {diagnostics:?}");
}

const RECORDS_SOURCE: &[u8] = b"scope main;

const io := scope \"std/io\";

const Record := struct {
    small: u8;
    large: u32;
};

const RECORDS: Record[2] = records_make();

const records_make := fn() -> Record[2] {
    let records: Record[2] = .{ .{ small = 0x5a, large = 0x12345678 }, .{ small = 0xa5, large = 0x7654321f } };
    return records;
};

const main := fn() {
    let mut small: u8 = 0;
    let mut large: u32 = 0;
    for index in 0..RECORDS.count {
        small = small ^ RECORDS[index].small;
        large = large ^ RECORDS[index].large;
    }
    if small == 0xff and large == 0x64606467 {
        io.println(\"records\");
    }
};
";

#[test]
fn r290_constant_padding_is_written_as_zero() {
    let executable = executable_built("r290_records", RECORDS_SOURCE);
    let records = [0x5a, 0, 0, 0, 0x78, 0x56, 0x34, 0x12, 0xa5, 0, 0, 0, 0x1f, 0x32, 0x54, 0x76];
    if let Err(message) = read_only_data_holds(&executable, &records) {
        panic!("the records with zero padding: {message}");
    }
    let (code, events) = real_run("run", "r290_records", RECORDS_SOURCE);
    assert_eq!(code, 0, "nya run: {:?}", diagnostics_of(&events));
    assert_eq!(standard_output(&events), "records\n");
}

fn shape_source(main_body: &str) -> Vec<u8> {
    format!(
        "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const Shape := struct {{
    kind: type;
    width: u64;
}};

const SHAPE: Shape = .{{ kind = u32, width = 4 }};

const kind_size := fn() -> u64 {{
    return meta.size_of(SHAPE.kind);
}};

const KIND_SIZE: u64 = kind_size();

const main := fn() {{
{main_body}
}};
"
    )
    .into_bytes()
}

#[test]
fn r290_type_handle_read_at_run_time_is_error_naming_field() {
    let platform = platform_with_std(Seed(0));
    let compile_time = "    if KIND_SIZE == 4 {\n        io.println(\"four\");\n    }";
    let (_, code, diagnostics) = check_run(&platform, &shape_source(compile_time));
    assert_eq!((code, diagnostics.len()), (0, 0), "compile time code reads the type field: {diagnostics:?}");
    let run_time = "    let shape: Shape = SHAPE;\n    if shape.width == 4 {\n        io.println(\"four\");\n    }";
    let (_, code, diagnostics) = check_run(&platform, &shape_source(run_time));
    assert_eq!((code, diagnostics.len()), (1, 1), "a run time function reads the type field: {diagnostics:?}");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("kind"), "the error names the field: {text}");
}

/// One fixture: its program, the 1-based line of its one error and the text the message names, or `None` for a
/// program that checks clean.
struct Interning {
    name: &'static str,
    source: &'static str,
    error: Option<(u64, &'static str)>,
}

const INTERNING: &[Interning] = &[
    Interning {
        name: "a *mut reachable from the final value",
        source: r#"scope main;

const .{ list, meta } := scope "std";

const Holder := struct { target: *mut u64; };

const make := fn() -> Holder {
    let mut cells := list.DynamicArray(u64).create(meta.arena());
    _ = cells.push(7);
    return .{ target = &mut cells.items[0] };
};

const HELD := make();
"#,
        error: Some((13, "target")),
    },
    Interning {
        name: "a type handle a run time function reads",
        source: r#"scope main;

const Entry := struct { kind: type; count: u64; };

const ENTRY: Entry = .{ kind = u64, count = 1 };

const count := fn() -> u64 {
    return ENTRY.count;
};
"#,
        error: Some((5, "kind")),
    },
    Interning {
        name: "a meta.Code handle a run time function reads",
        source: r#"scope main;

const meta := scope "std/meta";

const Template := struct { body: meta.Code; uses: u64; };

const TEMPLATE: Template = .{ body = quote { 1 }, uses = 2 };

const uses := fn() -> u64 {
    return TEMPLATE.uses;
};
"#,
        error: Some((7, "body")),
    },
    Interning {
        name: "a scope handle a run time function reads",
        source: r#"scope main;

const meta := scope "std/meta";

const Entry := struct { home: meta.Scope; count: u64; };

const ENTRY: Entry = .{ home = meta.module(), count = 1 };

const count := fn() -> u64 {
    return ENTRY.count;
};
"#,
        error: Some((7, "home")),
    },
    Interning {
        name: "a type handle compile time code reads",
        source: r#"scope main;

const Entry := struct { kind: type; count: u64; };

const ENTRY: Entry = .{ kind = u64, count = 1 };

const KIND_SIZE: u64 = size_of(ENTRY.kind);

const size := fn() -> u64 {
    return KIND_SIZE;
};
"#,
        error: None,
    },
    Interning {
        name: "a pointer into a freed allocation",
        source: r#"scope main;

const Pointer := struct { target: *u64; };

const dangle := fn() -> Pointer {
    let value: u64 = 3;
    return .{ target = &value };
};

const DANGLING := dangle();
"#,
        error: Some((10, "target")),
    },
    Interning {
        name: "a pointer into a foreign allocation",
        source: r#"scope main;

const meta := scope "std/meta";

const Pointer := struct { target: *u64; };

const LOOSE: Pointer = .{ target = meta.dangling(*u64) };
"#,
        error: Some((7, "target")),
    },
    Interning {
        name: "an empty slice, its start meta.dangling and its count 0, that a run time function reads",
        source: r#"scope main;

const NONE: Slice(*u64) = .{};

const none_count := fn() -> u64 {
    return NONE.count;
};
"#,
        error: None,
    },
    Interning {
        name: "comparing pointers into different allocations",
        source: r#"scope main;

const meta := scope "std/meta";

const FIRST: u64[2] = .{ 1, 2 };
const SECOND: u64[2] = .{ 3, 4 };

const SAME: b8 = meta.same(&FIRST[0], &SECOND[0]);
"#,
        error: Some((8, "meta.same")),
    },
    Interning {
        name: "ordering pointers into different allocations",
        source: r#"scope main;

const meta := scope "std/meta";

const FIRST: u64[2] = .{ 1, 2 };
const SECOND: u64[2] = .{ 3, 4 };

const ORDERED := meta.address_order(&FIRST[0], &SECOND[0]);
"#,
        error: Some((8, "address_order")),
    },
    Interning {
        name: "a pointer turned into an integer",
        source: r#"scope main;

const meta := scope "std/meta";

const FIRST: u64[2] = .{ 1, 2 };

const ADDRESS: u64 = meta.address(&FIRST[0]);
"#,
        error: Some((7, "meta.address")),
    },
];

/// Each interning error of R-290 is one error at its constant naming the field or the call, while a handle read only at
/// compile time and an empty slice, whose `meta.dangling` start is never read, R-277, check clean.
#[test]
fn r290_each_interning_error_is_one_error_naming_what_it_found() {
    let platform = platform_with_std(Seed(0));
    for fixture in INTERNING {
        let (_, code, diagnostics) = check_run(&platform, fixture.source.as_bytes());
        match fixture.error {
            None => assert_eq!((code, diagnostics.len()), (0, 0), "{}: {diagnostics:?}", fixture.name),
            Some((line, named)) => {
                assert_eq!((code, diagnostics.len()), (1, 1), "{}: one error: {diagnostics:?}", fixture.name);
                assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line), "{}: its line", fixture.name);
                let message = diagnostics[0]["message"].as_str().unwrap_or_default();
                assert!(message.contains(named), "{}: the error names `{named}`: {message}", fixture.name);
            }
        }
    }
}
