//! `crates/frontend/src/meta.rs`: the meta primitives, `meta.storage_literal` among them, through `nya check`.
//!
//! The meta primitives over memory: zero and default, R-117, R-266; pointer identity and order within a provenance,
//! R-327, R-290; byte views of `Plain` values, R-331. Each program is checked by `nya check`, its compile time
//! assertions decided while checking, R-121.
//!
//! Reflection, constructed types and the `meta` primitives, through `nya check` and `nya run`: R-071's type identity,
//! R-072's and R-175's reflection over declarations and their tags, R-225's run time type information, R-243's
//! constructed scopes, R-248's imports, R-251's typed arguments and R-370's clauses. A compile time fact is checked by
//! a call to `holds`, whose `requires` entry over a compile time parameter fails the build at a call whose fact is
//! false, R-082, and each fact is also checked negated, which must fail at its own line, so no fact holds vacuously.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{
    Faults, FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, SimulatedConsole, SimulatedFileSystem,
    seeded_run,
};

use super::check::{
    SOURCE_PATH, assert_checks, assert_one_error_at, check_one_error, check_run, line_containing, platform_with_std,
    with_meta,
};
use super::session::{check_run as traced_check_run, executions_added, lsp_session};

/// A struct for `meta.storage_literal` to build from named fields.
const READING: &str = "const Reading := struct {
    sensor: u32;
    value: s64;
};

";

#[test]
fn r280_storage_literal_builds_named_fields_or_a_storage_from_a_list() {
    let platform = platform_with_std(Seed(0));
    let built = with_meta(&format!(
        "{READING}const main := fn() {{
    let reading: Reading = meta.storage_literal(Reading, .{{ sensor = 7, value = 10 }});
    let items: meta.storage(s64, 3) = meta.storage_literal(meta.storage(s64, 3), .{{ 10, 20, 30 }});
    let values: s64[3] = meta.storage_literal(s64[3], .{{ items = items }});
    let empty: Slice(*s64) = meta.storage_literal(Slice(*s64), .{{}});
    let writing: Slice(*mut s64) = meta.storage_literal(Slice(*mut s64), .{{}});
    let none: u64 = writing.count;
}};
"
    ));
    assert_checks(
        &platform,
        built.as_bytes(),
        "a struct from named fields, a storage from a list, an array from its storage, both slices from `.{}`",
    );
    let listed_struct = with_meta(&format!(
        "{READING}const main := fn() {{
    let reading: Reading = meta.storage_literal(Reading, .{{ 7, 10 }});
}};
"
    ));
    assert_one_error_at(
        &platform,
        listed_struct.as_bytes(),
        line_containing(&listed_struct, "meta.storage_literal(Reading"),
        "a struct builds from named fields",
    );
    let named_storage = with_meta(
        "const main := fn() {
    let items: meta.storage(s64, 2) = meta.storage_literal(meta.storage(s64, 2), .{ first = 10, second = 20 });
};
",
    );
    assert_one_error_at(
        &platform,
        named_storage.as_bytes(),
        line_containing(&named_storage, "meta.storage_literal(meta.storage"),
        "a storage builds from a list",
    );
}

/// `nya check` over `source`: the exit code and the line of each diagnostic's primary span, in order.
pub fn check_lines(source: &str) -> (u8, Vec<u64>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let lines = diagnostics.iter().map(|diagnostic| diagnostic["spans"][0]["line"].as_u64().unwrap_or(0)).collect();
    (code, lines)
}

/// The 1-based line of the first line of `source` holding `needle`.
pub fn line_of(source: &str, needle: &str) -> u64 {
    let index = source.lines().position(|line| line.contains(needle)).expect("the needle is in the source");
    u64::try_from(index).expect("a line index fits") + 1
}

/// Checks that `source` gives exactly one error, on the line holding `needle`.
pub fn assert_one_error_on_needle(source: &str, needle: &str, what: &str) {
    assert_eq!(check_lines(source), (1, vec![line_of(source, needle)]), "{what}:\n{source}");
}

/// A program importing `std/meta`, with `declarations` at file scope and `statements` in `main`.
fn meta_program(declarations: &str, statements: &str) -> String {
    format!(
        "scope main;\n\nconst meta := scope \"std/meta\";\n\n{declarations}\nconst main := fn() {{\n{statements}}};\n"
    )
}

const OPTIONAL_POINTER_ZERO: &str = "\
const Walk := struct {
    pending: ?*u32;
    count: u64;
};

const is_none := fn(target: ?*u32) -> b8 {
    return switch target {
        case .some(_): { false };
        case .none: { true };
    };
};

const is_absent := fn(callback: ?c_fn(value: s32) -> s32) -> b8 {
    return switch callback {
        case .some(_): { false };
        case .none: { true };
    };
};

const ZERO_POINTER_IS_NONE := is_none(meta.zero(?*u32));
const ZERO_FIELD_IS_NONE := is_none(meta.zero(Walk).pending);
const ZERO_COUNT := meta.zero(Walk).count;
const ZERO_CALLBACK_IS_NONE := is_absent(meta.zero(?c_fn(value: s32) -> s32));
";

#[test]
fn r266_zero_of_an_optional_pointer_is_none_and_of_a_bare_pointer_an_error() {
    let holds = meta_program(
        OPTIONAL_POINTER_ZERO,
        "    assert ZERO_POINTER_IS_NONE;\n    assert ZERO_FIELD_IS_NONE;\n    assert ZERO_COUNT == 0;\n    assert ZERO_CALLBACK_IS_NONE;\n",
    );
    assert_eq!(
        check_lines(&holds),
        (0, Vec::new()),
        "meta.zero(?*u32) and meta.zero(?c_fn(...)) are .none, the null address:\n{holds}"
    );
    let refuted = meta_program(OPTIONAL_POINTER_ZERO, "    assert ZERO_POINTER_IS_NONE == false;\n");
    assert_one_error_on_needle(&refuted, "assert ZERO_POINTER_IS_NONE == false;", "a false compile time assert fails");
    let refuted = meta_program(OPTIONAL_POINTER_ZERO, "    assert ZERO_CALLBACK_IS_NONE == false;\n");
    assert_one_error_on_needle(&refuted, "assert ZERO_CALLBACK_IS_NONE == false;", "the zero of ?c_fn(...) is .none");
    let pointer = meta_program("const BARE := meta.zero(*u32);\n", "    let bare := BARE;\n");
    assert_one_error_on_needle(&pointer, "meta.zero(*u32)", "a *T is never null, so it has no zero");
    let writable = meta_program("const BARE := meta.zero(*mut u32);\n", "    let bare := BARE;\n");
    assert_one_error_on_needle(&writable, "meta.zero(*mut u32)", "a *mut T is never null, so it has no zero");
    let holder = meta_program(
        "const Holder := struct {\n    target: *u32;\n};\n\nconst HELD := meta.zero(Holder);\n",
        "    let held := HELD;\n",
    );
    assert_one_error_on_needle(
        &holder,
        "meta.zero(Holder)",
        "a type holding a bare *T outside an optional has no zero",
    );
    let text = meta_program("const TEXT := meta.zero(String);\n", "    let text := TEXT;\n");
    assert_one_error_on_needle(&text, "meta.zero(String)", "a String views bytes through a pointer, so it has no zero");
}

#[test]
fn r266_zero_is_never_the_none_of_another_optional() {
    let cases = [
        ("const ZERO := meta.zero(?u32);\n", "meta.zero(?u32)"),
        ("const ZERO := meta.zero(?String);\n", "meta.zero(?String)"),
        ("const ZERO := meta.zero(?Slice(*u32));\n", "meta.zero(?Slice(*u32))"),
        (
            "const Fault := union {\n    broken;\n};\n\nconst ZERO := meta.zero(Result(u32, Fault));\n",
            "meta.zero(Result(u32, Fault))",
        ),
    ];
    for (declarations, needle) in cases {
        let source = meta_program(declarations, "    let zero := ZERO;\n");
        assert_one_error_on_needle(&source, needle, "a union over a non-pointer carries a tag and has no zero");
    }
}

const DEFAULT_OVER_ZERO: &str = "\
const Settings := struct {
    volume: u32 = 7;
    muted: b8 = true;
};

const is_none := fn(bound: ?u32) -> b8 {
    return switch bound {
        case .some(_): { false };
        case .none: { true };
    };
};

const DEFAULT_VOLUME := meta.default(Settings).volume;
const DEFAULT_MUTED := meta.default(Settings).muted;
const ZERO_VOLUME := meta.zero(Settings).volume;
const ZERO_MUTED := meta.zero(Settings).muted;
const DEFAULT_LIMIT_IS_NONE := is_none(meta.default(?u32));
const DEFAULT_COUNT := meta.default(u64);
";

#[test]
fn r266_default_is_the_declared_default_before_zero_bytes() {
    let holds = meta_program(
        DEFAULT_OVER_ZERO,
        "    assert DEFAULT_VOLUME == 7;\n    assert DEFAULT_MUTED;\n    assert ZERO_VOLUME == 0;\n    assert ZERO_MUTED == false;\n    assert DEFAULT_LIMIT_IS_NONE;\n    assert DEFAULT_COUNT == 0;\n",
    );
    assert_eq!(check_lines(&holds), (0, Vec::new()), "defaults first, zero only without one:\n{holds}");
    let refuted = meta_program(DEFAULT_OVER_ZERO, "    assert DEFAULT_VOLUME == 0;\n");
    assert_one_error_on_needle(&refuted, "assert DEFAULT_VOLUME == 0;", "the default is the field default, not zero");
    let neither = meta_program("const NOTHING := meta.default(*u32);\n", "    let nothing := NOTHING;\n");
    assert_one_error_on_needle(&neither, "meta.default(*u32)", "a type with neither a default nor a zero is an error");
}

const ONE_PROVENANCE: &str = "\
const ITEMS: u32[4] = .{ 1, 2, 3, 4 };

const is_less := fn(order: Order) -> b8 {
    return switch order {
        case .less: { true };
        case .equal, .greater: { false };
    };
};

const STEP_IS_SAME := meta.same(meta.element(&ITEMS[0], 2), &ITEMS[2]);
const NEIGHBOUR_IS_SAME := meta.same(&ITEMS[0], &ITEMS[1]);
const FIRST_BEFORE_LAST := is_less(meta.address_order(&ITEMS[0], &ITEMS[3]));
";

const TWO_PROVENANCES: &str = "\
const FIRST: u32 = 1;
const SECOND: u32 = 2;

const is_less := fn(order: Order) -> b8 {
    return switch order {
        case .less: { true };
        case .equal, .greater: { false };
    };
};
";

#[test]
fn r327_compile_time_pointers_compare_and_order_only_within_one_provenance() {
    let holds = meta_program(
        ONE_PROVENANCE,
        "    assert STEP_IS_SAME;\n    assert NEIGHBOUR_IS_SAME == false;\n    assert FIRST_BEFORE_LAST;\n",
    );
    assert_eq!(check_lines(&holds), (0, Vec::new()), "within one constant pointers compare and order:\n{holds}");
    let refuted = meta_program(ONE_PROVENANCE, "    assert NEIGHBOUR_IS_SAME;\n");
    assert_one_error_on_needle(&refuted, "assert NEIGHBOUR_IS_SAME;", "two elements are two addresses");
    let same = meta_program(
        &format!("{TWO_PROVENANCES}\nconst ACROSS := meta.same(&FIRST, &SECOND);\n"),
        "    assert ACROSS == false;\n",
    );
    assert_one_error_on_needle(&same, "meta.same(&FIRST, &SECOND)", "meta.same across two provenances at compile time");
    let order = meta_program(
        &format!("{TWO_PROVENANCES}\nconst ACROSS := is_less(meta.address_order(&FIRST, &SECOND));\n"),
        "    assert ACROSS;\n",
    );
    assert_one_error_on_needle(&order, "meta.address_order(&FIRST, &SECOND)", "ordering across two provenances");
    let address = meta_program(
        &format!("{TWO_PROVENANCES}\nconst ADDRESS := meta.address(&FIRST);\n"),
        "    assert ADDRESS > 0;\n",
    );
    assert_one_error_on_needle(&address, "meta.address(&FIRST)", "meta.address exists at run time only");
    let past_end = meta_program(
        &format!("{ONE_PROVENANCE}\nconst PAST_END := *meta.element(&ITEMS[0], 4);\n"),
        "    assert PAST_END == 0;\n",
    );
    assert_one_error_on_needle(
        &past_end,
        "*meta.element(&ITEMS[0], 4)",
        "a read one past the end leaves the provenance",
    );
}

/// A standing lint of R-327 and R-165 over the checkout's `std/`, outside P3's gate set: no std code hashes or orders
/// by address. Its planted case, a `hash` and a `less` over `meta.address` in a simulated `std/`, holds the scan to
/// finding what it looks for, so the lint never passes by reading nothing.
#[test]
fn std_hashes_and_orders_by_no_address() {
    let planted = SimulatedFileSystem::new(Seed(327), Faults::NONE);
    let table = "\
const meta := scope \"std/meta\";

pub const hash := fn(key: *u64) -> u64 {
    return meta.address(key);
};
";
    let order = "\
const meta := scope \"std/meta\";

pub const less := fn(left: *u64, right: *u64) -> b8 {
    let left_address := meta.address(left);
    return left_address < meta.address(right);
};

pub const identity := fn(pointer: *u64) -> u64 {
    return meta.address(pointer);
};
";
    planted.write(Path::new("lib/std/table.nl"), table.as_bytes()).expect("the planted table writes");
    planted.write(Path::new("lib/std/order/less.nl"), order.as_bytes()).expect("the planted order writes");
    planted.write(Path::new("lib/std/order/notes.txt"), b"hash meta.address(< >)\n").expect("a non-nl file writes");
    assert_eq!(
        address_hashing_or_ordering(&planted, Path::new(STD_DIRECTORIES[0])),
        ["lib/std/order/less.nl:4", "lib/std/order/less.nl:5", "lib/std/table.nl:4"].map(str::to_owned),
        "the scan finds a hash and a less over meta.address, and neither an identity nor a file outside .nl"
    );
    assert_eq!(
        STD_DIRECTORIES.map(|scope| address_hashing_or_ordering(&RealFileSystem::new(), Path::new(scope))).concat(),
        Vec::<String>::new(),
        "no std code hashes or orders by address"
    );
}

/// The checkout's `std/` and `language/`, every `.nl` under them.
const STD_DIRECTORIES: [&str; 2] = ["lib/std", "lib/language"];
/// The words naming a function that hashes or orders, and the calls that do, R-327, R-165.
const HASHING_OR_ORDERING: &[&str] = &["hash", "order", "compare", "less", "greater", "sort"];

/// Every line of a `.nl` file under `root` calling `meta.address` inside a function whose name hashes or orders, or on
/// a line that hashes, orders or compares by `<` or `>`, as `path:line`, paths sorted.
fn address_hashing_or_ordering(files: &dyn FileSystem, root: &Path) -> Vec<String> {
    let mut pending = vec![root.to_path_buf()];
    let mut sources = Vec::new();
    while let Some(directory) = pending.pop() {
        for path in files.read_dir(&directory).expect("the directory lists") {
            if files.read_dir(&path).is_ok() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "nl") {
                sources.push(path);
            }
        }
    }
    sources.sort();
    let mut found = Vec::new();
    for path in sources {
        let text = String::from_utf8(files.read(&path).expect("a source reads")).expect("a source is UTF-8");
        let mut function = String::new();
        for (index, line) in text.lines().enumerate() {
            if let Some((head, _)) = line.split_once(":= fn")
                && let Some(name) =
                    head.trim().strip_prefix("pub const ").or_else(|| head.trim().strip_prefix("const "))
            {
                function = name.trim().to_lowercase();
            }
            if !line.contains("meta.address(") {
                continue;
            }
            let compared = line.replace("->", "").contains(['<', '>']);
            let named = HASHING_OR_ORDERING.iter().any(|word| function.contains(word) || line.contains(word));
            if compared || named {
                found.push(format!("{}:{}", path.display(), index + 1));
            }
        }
    }
    found
}

const PLAIN_VIEWS: &str = "\
@c_layout
const Pair := struct {
    left: u32;
    right: u32;
};

const WORDS: u32[4] = .{ 1, 2, 3, 4 };
const WORD_BYTES := meta.bytes(&WORDS).count;
const WORD_BYTE_FOUR := meta.bytes(&WORDS)[4];
const PAIR: Pair = .{ left = 1, right = 2 };
const PAIR_BYTES := meta.bytes(&PAIR).count;
const LANES := meta.zero(f32x4);
const LANE_BYTES := meta.bytes(&LANES).count;

const words_written := fn() -> u32 {
    let mut words: u32[4] = .{ 5, 6, 7, 8 };
    let view := meta.bytes_mut(&mut words);
    view[0] = 9;
    view[5] = 1;
    return words[0] + words[1] * 1000;
};

const WORDS_WRITTEN := words_written();
";

#[test]
fn r331_bytes_views_only_plain_values() {
    let holds = meta_program(
        PLAIN_VIEWS,
        "    assert WORD_BYTES == 16;\n    assert WORD_BYTE_FOUR == 2;\n    assert PAIR_BYTES == 8;\n    assert LANE_BYTES == 16;\n    assert WORDS_WRITTEN == 9 + 262 * 1000;\n",
    );
    assert_eq!(
        check_lines(&holds),
        (0, Vec::new()),
        "u32[4], f32x4 and a padless @c_layout struct are Plain, the view is the value's own little endian bytes and a \
         write through bytes_mut shows in the value:\n{holds}"
    );
    let refutations = [
        ("    assert WORD_BYTES == 4;\n", "a u32[4] views as 16 bytes"),
        ("    assert WORD_BYTE_FOUR == 0;\n", "byte 4 is the low byte of the second word, 2"),
        ("    assert WORDS_WRITTEN == 5 + 6 * 1000;\n", "the writes through the view reach the words"),
    ];
    for (statement, what) in refutations {
        let refuted = meta_program(PLAIN_VIEWS, statement);
        assert_one_error_on_needle(&refuted, statement.trim(), what);
    }
    let cases = [
        (
            "const Switches := struct {\n    left: b8;\n    right: b8;\n};\n",
            "    let switches: Switches = .{ left = true, right = false };\n    let view := meta.bytes(&switches);\n",
            "a b8 field has invalid patterns",
        ),
        (
            "const Mode := enum u8 {\n    idle;\n    running;\n};\n\nconst Status := struct {\n    mode: Mode;\n    level: u8;\n};\n",
            "    let status: Status = .{ mode = .idle, level = 1 };\n    let view := meta.bytes(&status);\n",
            "a closed enum field has invalid patterns",
        ),
        (
            "const Padded := struct {\n    wide: u32;\n    narrow: u8;\n};\n",
            "    let padded: Padded = .{ wide = 1, narrow = 2 };\n    let view := meta.bytes(&padded);\n",
            "padding has no value",
        ),
        ("", "    let text: String = \"abc\";\n    let view := meta.bytes(&text);\n", "a String holds a pointer"),
        ("", "    let letter: char = 'a';\n    let view := meta.bytes(&letter);\n", "a char is no Plain type"),
        (
            "@niche(0)\nconst Slot := struct {\n    index: u32;\n};\n",
            "    let slot: Slot = .{ index = 3 };\n    let view := meta.bytes(&slot);\n",
            "a type declaring @niche is no Plain type",
        ),
        (
            "const Switches := struct {\n    left: b8;\n    right: b8;\n};\n",
            "    let mut switches: Switches = .{ left = true, right = false };\n    let view := meta.bytes_mut(&mut switches);\n",
            "bytes_mut takes only Plain values too",
        ),
    ];
    for (declarations, statements, what) in cases {
        let source = meta_program(declarations, statements);
        assert_one_error_on_needle(&source, "let view := meta.bytes", what);
    }
}

/// Where the programs `nya run` builds on the real platform are written, under the build output.
const RUN_DIRECTORY: &str = "target/frontend_meta";

/// Every fact fixture's head: its scope line, `std/meta` and `holds`.
const FACTS_HEAD: &str = "scope main;

const meta := scope \"std/meta\";

/// Fails the build at a call whose fact is false: an entry over a compile time parameter, R-082.
const holds := fn($fact: b8)
requires fact
{
};

";

/// The 1-based line and column of the first byte of `needle` in `source`.
pub fn source_position(source: &str, needle: &str) -> (u64, u64) {
    let offset = source.find(needle).unwrap_or_else(|| panic!("`{needle}` stands in the source"));
    let line_start = source[..offset].rfind('\n').map_or(0, |index| index + 1);
    let column = u64::try_from(offset - line_start + 1).expect("a column fits");
    (line_of(source, needle), column)
}

/// The file, line and column of a diagnostic's primary span.
pub fn diagnostic_position(diagnostic: &serde_json::Value) -> (Option<&str>, Option<u64>, Option<u64>) {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    let span = spans.iter().find(|span| span["primary"] == true).unwrap_or(&spans[0]);
    (span["file"].as_str(), span["line"].as_u64(), span["column"].as_u64())
}

/// `nya check` over `source` as `/project/main.nl` gives no diagnostic and exits 0.
pub fn checks_clean(platform: &Platform, source: &str, what: &str) {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// A fixture of `FACTS_HEAD`, `declarations` and a function calling `holds` once per fact, one a line.
fn facts_source(declarations: &str, facts: &[&str]) -> String {
    let calls: String = facts.iter().map(|fact| format!("    holds({fact});\n")).collect();
    format!("{FACTS_HEAD}{declarations}\nconst facts := fn() {{\n{calls}}};\n")
}

/// Every fact holds over `declarations`, and each fact negated alone is the one error, at its own call.
pub fn facts_hold(platform: &Platform, declarations: &str, facts: &[&str]) {
    checks_clean(platform, &facts_source(declarations, facts), "every fact holds");
    for (index, fact) in facts.iter().enumerate() {
        let negated = format!("not ({fact})");
        let mut flipped = facts.to_vec();
        flipped[index] = &negated;
        let source = facts_source(declarations, &flipped);
        check_one_error(platform, source.as_bytes(), &format!("holds({negated});"), &format!("`{fact}` negated"));
    }
}

/// A simulated platform holding `std` and each of `files`, a path and its text.
pub fn platform_with_files(files: &[(&str, &str)]) -> Platform {
    let platform = platform_with_std(Seed(0));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// `nya run` on the real platform over `main` and `files` written under `RUN_DIRECTORY/<name>/`: the exit code and the
/// program's standard output, every `output` event's text in order.
pub fn run_stdout(name: &str, main: &str, files: &[(&str, &str)]) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(RUN_DIRECTORY).join(name);
    for (file, text) in files.iter().chain(&[("main.nl", main)]) {
        platform.files.write(&directory.join(file), text.as_bytes()).expect("the program writes");
    }
    let main_path = directory.join("main.nl").to_string_lossy().into_owned();
    let code = cli::run(&["run", main_path.as_str(), "-format", "json"].map(str::to_owned), &platform);
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let stdout = output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, stdout)
}

/// Type constructors of every kind R-071 keys: a function building a type that captures its argument, one building a
/// type that captures nothing, a generic struct over a function value, one with a phantom parameter, ones over a float,
/// a `String` and a slice, R-311, and two functions, alike but for their lines, building a type over a function literal
/// capturing their argument.
const TYPE_CONSTRUCTORS: &[&str] = &[
    "const Wrapped := fn(T: type) -> type {
    return struct {
        value: T;
    };
};
",
    "const Fixed := fn(count: u64) -> type {
    return struct {
        value: u32;
    };
};
",
    "const Mapped := struct(step: fn(value: u32) -> u32) {
    value: u32;
};
",
    "const Tagged := struct(T: type, phantom: u64) {
    value: T;
};
",
    "const double := fn(value: u32) -> u32 {
    return value * 2;
};
",
    "const triple := fn(value: u32) -> u32 {
    return value * 3;
};
",
    "const Scaled := struct(T: type, scale: f64) {
    value: T;
};
",
    "const Named := struct(T: type, label: String) {
    value: T;
};
",
    "const Sized := struct(T: type, extents: Slice(*u32)) {
    value: T;
};
",
    "const Stepped := fn(offset: u32) -> type {
    return Mapped(fn[offset](value: u32) -> u32 {
        return value + offset;
    });
};
",
    "const Strided := fn(offset: u32) -> type {
    return Mapped(fn[offset](value: u32) -> u32 {
        return value + offset;
    });
};
",
];

/// Functions passing a value of one written type to the same type written again: each checks only when both are one
/// type. `Fixed(1)` and `Fixed(2)` are one, its struct capturing nothing; a float, a `String` and a slice key by bits and
/// content, and `Stepped(1)` twice is one literal at one source location with equal captures.
const TYPE_IDENTITIES: &[&str] = &[
    "const wrapped_pass := fn(wrapped: Wrapped(u32)) -> Wrapped(u32) {
    return wrapped;
};
",
    "const fixed_pass := fn(fixed: Fixed(1)) -> Fixed(2) {
    return fixed;
};
",
    "const mapped_pass := fn(mapped: Mapped(double)) -> Mapped(double) {
    return mapped;
};
",
    "const tagged_pass := fn(tagged: Tagged(u32, 1)) -> Tagged(u32, 1) {
    return tagged;
};
",
    "const scaled_pass := fn(scaled: Scaled(u32, 1.5)) -> Scaled(u32, 1.5) {
    return scaled;
};
",
    "const named_pass := fn(named: Named(u32, \"speed\")) -> Named(u32, \"speed\") {
    return named;
};
",
    "const sized_pass := fn(sized: Sized(u32, .{ 2, 3 })) -> Sized(u32, .{ 2, 3 }) {
    return sized;
};
",
    "const stepped_pass := fn(stepped: Stepped(1)) -> Stepped(1) {
    return stepped;
};
",
];

/// Each a function returning a value of one type as another, its return the one error: a captured argument, a function
/// argument, a phantom argument, a float's bits, `0.0` against `-0.0`, a `String`'s and a slice's content, a function
/// literal's captures and, its text and captures alike, its source location each distinguish their types.
const TYPE_DISTINCTIONS: &[(&str, &str)] = &[
    (
        "const wrapped_wide := fn(narrow: Wrapped(u32)) -> Wrapped(u64) {
    return narrow;
};
",
        "return narrow;",
    ),
    (
        "const mapped_other := fn(doubled: Mapped(double)) -> Mapped(triple) {
    return doubled;
};
",
        "return doubled;",
    ),
    (
        "const tagged_other := fn(first: Tagged(u32, 1)) -> Tagged(u32, 2) {
    return first;
};
",
        "return first;",
    ),
    (
        "const scaled_signed := fn(positive: Scaled(u32, 0.0)) -> Scaled(u32, -0.0) {
    return positive;
};
",
        "return positive;",
    ),
    (
        "const named_other := fn(speed: Named(u32, \"speed\")) -> Named(u32, \"spin\") {
    return speed;
};
",
        "return speed;",
    ),
    (
        "const sized_other := fn(square: Sized(u32, .{ 2, 3 })) -> Sized(u32, .{ 2, 4 }) {
    return square;
};
",
        "return square;",
    ),
    (
        "const stepped_other := fn(once: Stepped(1)) -> Stepped(2) {
    return once;
};
",
        "return once;",
    ),
    (
        "const stepped_strided := fn(stepped: Stepped(1)) -> Strided(1) {
    return stepped;
};
",
        "return stepped;",
    ),
];

/// A type constructor over a raw pointer, which no key holds: the one error, at the parameter's declaration, R-311.
const TYPE_UNKEYABLE: &str = "const Pointed := struct(T: type, at: *u32) {
    value: T;
};
";

#[test]
fn r071_constructed_types_keyed_by_captures_and_generic_types_by_every_argument() {
    let platform = platform_with_std(Seed(0));
    let declarations = format!("scope main;\n\n{}{}", TYPE_CONSTRUCTORS.join("\n"), TYPE_IDENTITIES.join("\n"));
    checks_clean(&platform, &declarations, "each type written twice is one type");
    for (distinction, needle) in TYPE_DISTINCTIONS {
        let source = format!("{declarations}\n{distinction}");
        check_one_error(&platform, source.as_bytes(), needle, "two types, by an argument the key holds");
    }
    let unkeyable = format!("{declarations}\n{TYPE_UNKEYABLE}");
    check_one_error(
        &platform,
        unkeyable.as_bytes(),
        "const Pointed",
        "a type constructor's parameters take only keyable values",
    );
}

/// `elsewhere`, a declaration no type reads, returning `value`.
fn elsewhere(value: u64) -> String {
    format!("const elsewhere := fn() -> u32 {{\n    return {value};\n}};\n")
}

/// The largest value `elsewhere` returns before the edit; the edit adds `ELSEWHERE_VALUE_LIMIT` to it, so the edit
/// changes the text and never its line count.
const ELSEWHERE_VALUE_LIMIT: u64 = 1000;

#[test]
fn r071_type_identity_unchanged_by_declaration_shuffle_and_an_edit_elsewhere() {
    let test = SeededTest::new(
        "frontend",
        "meta::r071_type_identity_unchanged_by_declaration_shuffle_and_an_edit_elsewhere",
        10_000,
    );
    let (distinction, needle) = TYPE_DISTINCTIONS[0];
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let value = random.below(ELSEWHERE_VALUE_LIMIT);
        let (before, after) = (elsewhere(value), elsewhere(value + ELSEWHERE_VALUE_LIMIT));
        let mut declarations: Vec<&str> = TYPE_CONSTRUCTORS.iter().chain(TYPE_IDENTITIES).copied().collect();
        declarations.extend([distinction, before.as_str()]);
        for index in (1..declarations.len()).rev() {
            let other = usize::try_from(random.below(index as u64 + 1)).expect("an index fits usize");
            declarations.swap(index, other);
        }
        let source = format!("scope main;\n\n{}", declarations.join("\n"));
        let edited = source.replace(&before, &after);
        let platform = platform_with_files(&[(SOURCE_PATH, source.as_str())]);
        let session = lsp_session(&platform, &source, &[edited], &[]);
        let (line, _) = source_position(&source, needle);
        let lines = |version: u64| {
            session.published.get(&version).map(|reported| reported.iter().map(|(_, _, line)| *line).collect())
        };
        let (checked, edited_lines): (Option<Vec<u64>>, Option<Vec<u64>>) = (lines(1), lines(2));
        if session.code == 0 && checked == Some(vec![line]) && edited_lines == Some(vec![line]) {
            return Ok(());
        }
        Err(format!(
            "exit {}, published {:?}, expected one error at line {line} before and after the edit of `elsewhere` \
             in\n{source}",
            session.code, session.published
        ))
    });
}

const REFLECTED: &str = "const Bounds := struct {
    minimum: u32;
    maximum: u32;
};

const Command := struct {
    name: String;
};

const Reading := struct {
    #Bounds.{ minimum = 0, maximum = 9 }
    level: u8;
    total: u64;
};

#Command.{ name = \"start\" } const command_start := fn() {};

@must_use
const checked_total := fn() -> u32 {
    return 1;
};

const Tail := struct {
    total: u64;
    level: u8;
};

const level_set := fn(#Bounds.{ minimum = 0, maximum = 9 } level: u8) -> #Bounds.{ minimum = 1, maximum = 8 } u8 {
    return level;
};
";

#[test]
fn r072_meta_reflects_fields_types_names_marks_tags_sizes_and_padding() {
    facts_hold(
        &platform_with_std(Seed(0)),
        REFLECTED,
        &[
            "meta.fields(Reading).count == 2",
            "meta.fields(Reading)[0].name == \"level\"",
            "meta.fields(Reading)[1].name == \"total\"",
            "meta.same(meta.fields(Reading)[0].type, u8)",
            "meta.same(meta.fields(Reading)[1].type, u64)",
            "meta.fields(Reading)[0].padding == 7",
            "meta.fields(Reading)[1].padding == 0",
            "meta.fields(Tail)[0].padding == 0",
            "meta.fields(Tail)[1].padding == 7",
            "meta.size_of(Tail) == 16",
            "meta.marks(checked_total).count == 1",
            "meta.marks(command_start).count == 0",
            "meta.tag_find(meta.fields(Reading)[0], Bounds) is .some(_)",
            "meta.tag_find(meta.fields(Reading)[1], Bounds) is .none",
            "meta.tag_find(meta.fields(Reading)[0], Bounds).or(.{ minimum = 7, maximum = 7 }).maximum == 9",
            "meta.size_of(Reading) == 16",
            "meta.tags(command_start).count == 1",
            "meta.parameters(level_set).count == 1",
            "meta.parameters(level_set)[0].name == \"level\"",
            "meta.same(meta.parameters(level_set)[0].type, u8)",
            "meta.tags(meta.parameters(level_set)[0]).count == 1",
            "meta.marks(meta.parameters(level_set)[0]).count == 0",
            "meta.tag_find(meta.parameters(level_set)[0], Bounds).or(.{ minimum = 7, maximum = 7 }).maximum == 9",
            "meta.same(meta.result(level_set).type, u8)",
            "meta.tags(meta.result(level_set)).count == 1",
            "meta.marks(meta.result(level_set)).count == 0",
            "meta.tag_find(meta.result(level_set), Bounds).or(.{ minimum = 7, maximum = 7 }).minimum == 1",
            "meta.parameters(checked_total).count == 0",
        ],
    );
}

const TAGS_PATH: &str = "/project/tags.nl";
const TAGS: &str = "scope tags;

pub const Command := struct {
    name: String;
};

pub const Hidden := struct {};
";
const COMMANDS_PATH: &str = "/project/commands.nl";
const COMMANDS: &str = "scope commands;

const io := scope \"std/io\";
const tags := scope \"tags\";

#tags.Command.{ name = \"start\" } pub const command_start := fn() {
    io.println(\"start ran\");
};

#tags.Command.{ name = \"stop\" } #tags.Hidden.{} pub const command_stop := fn() {
    io.println(\"stop ran\");
};
";
const SOLO_PATH: &str = "/project/solo.nl";
const SOLO: &str = "scope solo;

const io := scope \"std/io\";
const tags := scope \"tags\";

#tags.Command.{ name = \"solo\" } pub const command_solo := fn() {
    io.println(\"solo ran\");
};
";
const TAGGED_MAIN: &str = "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";
const tags := scope \"tags\";
const commands := scope \"commands\";
const solo := scope \"solo\";

#tags.Command.{ name = \"help\" } const command_help := fn() {
    io.println(\"help ran\");
};

const COMMANDS := meta.tagged(tags.Command);
const IN_COMMANDS := meta.tagged_in(commands, tags.Command);
const HIDDEN := meta.tagged(tags.Hidden);
const SOLO_COMMANDS := meta.tagged_in(solo, tags.Command);
const made := meta.scope_make(.{ (\"made_help\", command_help) });
const IN_MADE := meta.tagged_in(made, tags.Command);

const command_run := fn(name: String) -> b8 {
    unroll for command in COMMANDS {
        if command.tag.name == name {
            command.target();
            return true;
        }
    }
    return false;
};

const main := fn() {
    if COMMANDS.count == 4 {
        io.println(\"four commands\");
    }
    if IN_COMMANDS.count == 2 {
        io.println(\"two in commands\");
    }
    if IN_MADE.count == 1 {
        io.println(\"one in made\");
    }
    if HIDDEN.count == 1 {
        io.println(\"one hidden\");
    }
    unroll for command in SOLO_COMMANDS {
        if command.tag.name == \"solo\" {
            command.target();
        }
    }
    if command_run(\"stop\") {
        io.println(\"stop found\");
    }
    if not command_run(\"missing\") {
        io.println(\"missing not found\");
    }
    if command_run(\"help\") {
        io.println(\"help found\");
    }
};
";
/// `COMMANDS` counts four, never the constructed `made.made_help`, which only `meta.tagged_in(made, ...)` reaches.
const TAGGED_OUTPUT: &str = "four commands\ntwo in commands\none in made\none hidden\nsolo ran\nstop ran\nstop found\n\
                             missing not found\nhelp ran\nhelp found\n";

#[test]
fn r175_tagged_collects_every_tagged_declaration_and_no_type_depends_on_it() {
    let files = [("tags.nl", TAGS), ("commands.nl", COMMANDS), ("solo.nl", SOLO)];
    let (code, stdout) = run_stdout("r175_tagged", TAGGED_MAIN, &files);
    assert_eq!((code, stdout.as_str()), (0, TAGGED_OUTPUT), "the collected tags are used at run time");
    let platform = platform_with_files(&[(TAGS_PATH, TAGS), (COMMANDS_PATH, COMMANDS), (SOLO_PATH, SOLO)]);
    let imports =
        "const tags := scope \"tags\";\nconst commands := scope \"commands\";\nconst solo := scope \"solo\";\n";
    facts_hold(
        &platform,
        imports,
        &[
            "meta.tags(commands.command_stop).count == 2",
            "meta.tags(commands.command_start).count == 1",
            "meta.tags(solo.command_solo).count == 1",
        ],
    );
    let layout = format!(
        "scope main;\n\nconst meta := scope \"std/meta\";\n{imports}\nconst Table := struct {{\n    \
         slots: u8[meta.tagged(tags.Command).count];\n}};\n"
    );
    check_one_error(&platform, layout.as_bytes(), "slots: u8[", "a layout read from `meta.tagged` is an error");
    let signature = format!(
        "scope main;\n\nconst meta := scope \"std/meta\";\n{imports}\nconst pick := fn(slots: \
         u8[meta.tagged(tags.Command).count]) {{\n}};\n"
    );
    check_one_error(&platform, signature.as_bytes(), "const pick", "a signature read from `meta.tagged` is an error");
}

const OVERLOADED: &str = "const area := fn(side: u32) -> u32 {
    return side * side;
};

const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};

const volume := fn(side: u32) -> u32 {
    return side * side * side;
};
";

#[test]
fn r175_declaration_names_every_overload_of_a_name() {
    facts_hold(
        &platform_with_std(Seed(0)),
        OVERLOADED,
        &["meta.declaration(area).count == 2", "meta.declaration(volume).count == 1"],
    );
}

const COUNTED_TAGS_PATH: &str = "/project/tags.nl";
const COUNTED_TAGS: &str = "scope tags;

pub const Command := struct {
    name: String;
};
";
const COUNTED_REGISTRY_PATH: &str = "/project/registry.nl";
const COUNTED_REGISTRY: &str = "scope registry;

const meta := scope \"std/meta\";
const tags := scope \"tags\";

const COMMANDS := meta.tagged(tags.Command);

pub const command_count := fn() -> u64 {
    return COMMANDS.count;
};
";
const COUNTED_MAIN: &str = "scope main;

const tags := scope \"tags\";
const registry := scope \"registry\";

#tags.Command.{ name = \"start\" } const command_start := fn() {};

const main := fn() {
    let count: u64 = registry.command_count();
};
";
/// What the edit appends to `main.nl`: one more function, tagged or not.
const COUNTED_TAGGED: &str = "\n#tags.Command.{ name = \"stop\" } const command_stop := fn() {};\n";
const COUNTED_UNTAGGED: &str = "\nconst command_stop := fn() {};\n";

#[test]
fn r175_adding_a_tagged_function_reruns_no_signature_query() {
    let platform = platform_with_files(&[
        (SOURCE_PATH, COUNTED_MAIN),
        (COUNTED_TAGS_PATH, COUNTED_TAGS),
        (COUNTED_REGISTRY_PATH, COUNTED_REGISTRY),
    ]);
    let unchanged = lsp_session(&platform, COUNTED_MAIN, &[], &[]);
    let tagged = lsp_session(&platform, COUNTED_MAIN, &[format!("{COUNTED_MAIN}{COUNTED_TAGGED}")], &[]);
    let untagged = lsp_session(&platform, COUNTED_MAIN, &[format!("{COUNTED_MAIN}{COUNTED_UNTAGGED}")], &[]);
    for session in [&unchanged, &tagged, &untagged] {
        assert_eq!(session.code, 0, "the server exits 0 after `exit`");
        assert_eq!(session.published.get(&1), Some(&Vec::new()), "the program checks clean");
    }
    for session in [&tagged, &untagged] {
        assert_eq!(session.published.get(&2), Some(&Vec::new()), "the program with the added function checks clean");
    }
    let signatures = ["declaration_signature"];
    let added = executions_added(&unchanged.events, &tagged.events, &signatures);
    assert_eq!(
        added.into_iter().collect::<Vec<_>>(),
        [("declaration_signature", 1)],
        "the added tagged function executes its own signature and reruns no other"
    );
    let tag_cost = executions_added(&untagged.events, &tagged.events, &signatures);
    assert_eq!(
        tag_cost.into_iter().collect::<Vec<_>>(),
        [("declaration_signature", 0)],
        "a tag on the added function reruns no signature query beyond the same function untagged"
    );
}

/// A constructed scope whose own entry reads `meta.tagged_in` over itself: a cycle through a constructed tagged scope.
const CYCLED: &str = "scope main;

const meta := scope \"std/meta\";

const Command := struct {
    name: String;
};

#Command.{ name = \"help\" } const command_help := fn() {};

const made := meta.scope_make(.{ (\"help\", command_help), (\"count\", meta.tagged_in(made, Command).count) });
";

#[test]
fn r175_cycle_through_a_constructed_tagged_scope_is_one_error_alike_in_check_and_the_server() {
    let platform = platform_with_files(&[(SOURCE_PATH, CYCLED)]);
    let (code, checked, _) = traced_check_run(&platform, SOURCE_PATH, &[]);
    let lines: Vec<u64> = checked.iter().map(|(_, _, line)| *line).collect();
    let (line, _) = source_position(CYCLED, "const made");
    assert_eq!((code, lines), (1, vec![line]), "one error at the scope whose entry reads its own tagged set");
    let session = lsp_session(&platform, CYCLED, &[], &[]);
    assert_eq!(session.code, 0, "the server exits 0 after `exit`");
    assert_eq!(session.published.get(&1), Some(&checked), "the server publishes what `nya check` reports");
}

const DESCRIBED: &str = "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const Bounds := struct {
    minimum: u32;
    maximum: u32;
};

const Reading := struct {
    #Bounds.{ minimum = 0, maximum = 9 }
    level: u8;
    total: u64;
};

const Other := struct {
    level: u8;
};

const describe := fn(value: meta.Any) {
    if let .some(reading) := meta.cast(Reading, value) {
        if reading.level == 3 {
            io.println(\"a reading at level 3\");
        }
        return;
    }
    if value.type_info.size == 1 and value.type_info.fields.count == 1 {
        io.println(\"one byte in one field, no reading\");
    }
};

const main := fn() {
    let reading: Reading = .{ level = 3, total = 9 };
    let other: Other = .{ level = 3 };
    describe(meta.any(&reading));
    describe(meta.any(&other));
    let info := meta.type_info(Reading);
    if info.size == 16 and info.fields.count == 2 {
        io.println(\"16 bytes in 2 fields\");
    }
    if info.name == \"Reading\" and info.alignment == 8 and info.fields[1].offset == 8 {
        io.println(\"Reading aligned to 8, total at 8\");
    }
    if info.fields[0].tags.count == 1 and info.fields[1].tags.count == 0 {
        io.println(\"one tag, on level\");
    }
    let bytes := meta.type_info(u8[4]);
    if bytes.size == 4 and bytes.element.name == \"u8\" and bytes.element.size == 1 {
        io.println(\"4 bytes of u8\");
    }
};
";
const DESCRIBED_OUTPUT: &str = "a reading at level 3\none byte in one field, no reading\n16 bytes in 2 fields\n\
                                Reading aligned to 8, total at 8\none tag, on level\n4 bytes of u8\n";

/// R-225's compile time facts' declarations: a tagged field, a marked one and a union's variants.
const DESCRIBED_FACTS: &str = "const Bounds := struct {
    minimum: u32;
    maximum: u32;
};

const Reading := struct {
    #Bounds.{ minimum = 0, maximum = 9 }
    level: u8;
    total: u64;
};

const Aligned := struct {
    flag: u8;
    @align(8)
    count: u32;
};

const Shape := union {
    circle: f32;
    square: u32;
    point;
};
";

#[test]
fn r225_type_info_describes_types_at_run_time_and_any_casts_only_through_the_check() {
    let (code, stdout) = run_stdout("r225_any", DESCRIBED, &[]);
    assert_eq!((code, stdout.as_str()), (0, DESCRIBED_OUTPUT), "a value learns its type at run time");
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        DESCRIBED_FACTS,
        &[
            "meta.type_info(Reading).size == 16",
            "meta.type_info(Reading).fields.count == 2",
            "meta.type_info(Reading).name == \"Reading\"",
            "meta.type_info(Reading).alignment == 8",
            "meta.type_info(Reading).fields[0].offset == 0",
            "meta.type_info(Reading).fields[1].offset == 8",
            "meta.type_info(Reading).fields[0].tags.count == 1",
            "meta.type_info(Reading).fields[1].tags.count == 0",
            "meta.type_info(u8[4]).size == 4",
            "meta.type_info(u8[4]).element.name == \"u8\"",
            "meta.type_info(u8[4]).element.size == 1",
            "meta.type_info(Aligned).fields[0].marks.count == 0",
            "meta.type_info(Aligned).fields[1].marks.count == 1",
            "meta.type_info(Aligned).fields[1].offset == 8",
            "meta.type_info(Shape).variants.count == 3",
            "meta.type_info(Shape).variants[0].name == \"circle\"",
            "meta.type_info(Shape).variants[2].name == \"point\"",
        ],
    );
    let forged =
        format!("{FACTS_HEAD}{DESCRIBED_FACTS}\nconst forged := fn() -> meta.Any {{\n    return .{{}};\n}};\n");
    check_one_error(&platform, forged.as_bytes(), "return .{};", "a `meta.Any` is built only by `meta.any(&value)`");
}

const CONSTRUCTED: &str = "const double := fn(value: u32) -> u32 {
    return value * 2;
};

const LIMIT: u32 = 7;

const Pair := struct {
    left: u32;
    right: u32;
};

const made := meta.scope_make(.{
    (\"twice\", double),
    (\"bound\", LIMIT),
    (\"Duo\", Pair),
    (\"inner\", meta.scope_make(.{ (\"x\", LIMIT) }))
});

const duo_sum := fn(duo: made.Duo) -> u32 {
    return made.twice(duo.left) + made.bound;
};
";

#[test]
fn r243_scope_make_constructs_a_scope_its_caller_binds() {
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        CONSTRUCTED,
        &[
            "made.bound == 7",
            "made.twice(3) == 6",
            "meta.size_of(made.Duo) == 8",
            "made.inner.x == 7",
            "meta.declaration(made.twice)[0].name == \"twice\"",
            "meta.declaration(double)[0].name == \"double\"",
        ],
    );
    let unbound = format!("{FACTS_HEAD}{CONSTRUCTED}\nconst bare := fn() -> u32 {{\n    return twice(3);\n}};\n");
    check_one_error(&platform, unbound.as_bytes(), "return twice(3);", "the made scope adds nothing to the file's");
    let missing =
        format!("{FACTS_HEAD}{CONSTRUCTED}\nconst other := fn() -> u32 {{\n    return made.thrice(3);\n}};\n");
    check_one_error(&platform, missing.as_bytes(), "return made.thrice(3);", "the made scope holds only its entries");
}

const HELPERS_PATH: &str = "/project/helpers.nl";
const HELPERS: &str = "scope helpers;

const shapes := scope \"shapes\";
const colors := scope \"colors\";

pub const area := fn() -> u32 {
    return shapes.side() * colors.depth();
};
";
const SHAPES_PATH: &str = "/project/shapes.nl";
const SHAPES: &str = "scope shapes;

pub const side := fn() -> u32 {
    return 3;
};
";
const COLORS_PATH: &str = "/project/colors.nl";
const COLORS: &str = "scope colors;

pub const depth := fn() -> u32 {
    return 8;
};
";

#[test]
fn r248_imports_list_a_scope_imports() {
    let platform = platform_with_files(&[(HELPERS_PATH, HELPERS), (SHAPES_PATH, SHAPES), (COLORS_PATH, COLORS)]);
    let declarations = "const helpers := scope \"helpers\";\nconst shapes := scope \"shapes\";\n";
    facts_hold(&platform, declarations, &["meta.imports(helpers).count == 2", "meta.imports(shapes).count == 0"]);
}

const EXPECTED: &str = "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const expect := fn(condition: meta.Expression) -> b8 {
    io.println(meta.source(condition));
    return meta.value(b8, condition);
};

const main := fn() {
    let count: u32 = 3;
    if expect(count > 2) {
        io.println(\"count above two\");
    }
    if not expect(count > 5) {
        io.println(\"count at most five\");
    }
};
";
const EXPECTED_OUTPUT: &str = "count > 2\ncount above two\ncount > 5\ncount at most five\n";

#[test]
fn r251_expression_parameter_receives_tree_and_value_and_takes_no_dollar() {
    let (code, stdout) = run_stdout("r251_expression", EXPECTED, &[]);
    assert_eq!((code, stdout.as_str()), (0, EXPECTED_OUTPUT), "the tree's source and the run time value");
    let platform = platform_with_std(Seed(0));
    let dollar = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst expect := fn($condition: meta.Expression) \
                  -> b8 {\n    return meta.value(b8, condition);\n};\n";
    check_one_error(&platform, dollar.as_bytes(), "const expect", "a `meta.Expression` parameter takes no `$`");
    let spliced = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst expect := fn(condition: meta.Expression) \
                   -> b8 {\n    let code := quote { $condition };\n    return meta.value(b8, condition);\n};\n";
    check_one_error(
        &platform,
        spliced.as_bytes(),
        "let code := quote",
        "a function not returning `meta.Code` never splices",
    );
}

const CLAUSED: &str = "const clamp := fn(value: s32, low: s32, high: s32, flag: b8) -> s32
requires low <= high and low <= value and flag
{
    return value;
};

const plain := fn(value: s32) -> s32 {
    return value;
};

const ENTRY_COUNT := meta.clause(clamp).count;

const Slots := struct {
    items: u8[ENTRY_COUNT];
};
";

/// R-370's facts over `CLAUSED`: each entry a typed tree with its source, the names it reads and a comparison's operator
/// and sides, `.none` the operator of the entry that is no comparison.
const CLAUSE_FACTS: &[&str] = &[
    "meta.clause(clamp).count == 3",
    "meta.clause(plain).count == 0",
    "meta.size_of(Slots) == 3",
    "meta.source(meta.clause(clamp)[0]) == \"low <= high\"",
    "meta.source(meta.clause(clamp)[1]) == \"low <= value\"",
    "meta.source(meta.clause(clamp)[2]) == \"flag\"",
    "meta.clause(clamp)[0].names.count == 2",
    "meta.clause(clamp)[1].names.count == 2",
    "meta.clause(clamp)[2].names.count == 1",
    "meta.clause(clamp)[2].operator == .none",
    "meta.source(meta.clause(clamp)[0].left) == \"low\"",
    "meta.source(meta.clause(clamp)[0].right) == \"high\"",
    "meta.source(meta.clause(clamp)[1].right) == \"value\"",
    "meta.clause(clamp)[0].operator == .less_equal",
    "meta.clause(clamp)[1].operator == .less_equal",
];

/// The fact the session negates: the first entry's operator.
const CLAUSE_OPERATOR_FACT: &str = "meta.clause(clamp)[0].operator == .less_equal";

/// `CLAUSED` with `clamp`'s body edited, its head untouched.
fn clause_body_edited() -> String {
    let edited = CLAUSED.replacen(
        "{\n    return value;\n};\n\nconst plain",
        "{\n    if value > high {\n        return high;\n    }\n    return value;\n};\n\nconst plain",
        1,
    );
    assert_ne!(edited, CLAUSED, "the edit changes `clamp`'s body");
    edited
}

#[test]
fn r370_clause_returns_requires_entries_readable_anywhere_and_unchanged_by_a_body_edit() {
    let platform = platform_with_std(Seed(0));
    facts_hold(&platform, CLAUSED, CLAUSE_FACTS);
    let edited = clause_body_edited();
    facts_hold(&platform, &edited, CLAUSE_FACTS);
    let source = facts_source(CLAUSED, CLAUSE_FACTS);
    let session_platform = platform_with_files(&[(SOURCE_PATH, source.as_str())]);
    let session = lsp_session(&session_platform, &source, &[facts_source(&edited, CLAUSE_FACTS)], &[]);
    assert_eq!(session.code, 0, "the server exits 0 after `exit`");
    let published = (session.published.get(&1), session.published.get(&2));
    assert_eq!(published, (Some(&Vec::new()), Some(&Vec::new())), "every fact holds before and after the body edit");
    let negated = format!("not ({CLAUSE_OPERATOR_FACT})");
    let mut flipped = CLAUSE_FACTS.to_vec();
    let operator_index =
        CLAUSE_FACTS.iter().position(|fact| *fact == CLAUSE_OPERATOR_FACT).expect("the facts hold the operator's");
    flipped[operator_index] = &negated;
    let source = facts_source(CLAUSED, &flipped);
    let session_platform = platform_with_files(&[(SOURCE_PATH, source.as_str())]);
    let edited_source = facts_source(&edited, &flipped);
    let session = lsp_session(&session_platform, &source, std::slice::from_ref(&edited_source), &[]);
    let expected = (Some(vec![line_of(&source, &negated)]), Some(vec![line_of(&edited_source, &negated)]));
    let lines = |version: u64| -> Option<Vec<u64>> {
        session.published.get(&version).map(|reported| reported.iter().map(|(_, _, line)| *line).collect())
    };
    assert_eq!((lines(1), lines(2)), expected, "the negated operator fact fails at its call before and after the edit");
    let sideless = facts_source(CLAUSED, &["meta.source(meta.clause(clamp)[2].left) == \"flag\""]);
    check_one_error(&platform, sideless.as_bytes(), "meta.clause(clamp)[2].left", "only a comparison has its sides");
}
