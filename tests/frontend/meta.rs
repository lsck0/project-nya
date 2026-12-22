//! `crates/frontend/src/meta.rs`: the meta primitives, `meta.storage_literal` among them, through `nya check`.
//!
//! The meta primitives over memory: zero and default, R-117, R-266; pointer identity and order within a provenance,
//! R-327, R-290; byte views of `Plain` values, R-331. Each program is checked by `nya check`, its compile time
//! assertions decided while checking, R-121.

use std::path::Path;

use harness::sim::{Faults, FileSystem, RealFileSystem, Seed, SimulatedFileSystem};

use super::check::{assert_checks, assert_one_error_at, check_run, line_containing, platform_with_std, with_meta};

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
        case .some(_) { false }
        case .none { true }
    };
};

const is_absent := fn(callback: ?c_fn(value: s32) -> s32) -> b8 {
    return switch callback {
        case .some(_) { false }
        case .none { true }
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

const is_none := fn(limit: ?u32) -> b8 {
    return switch limit {
        case .some(_) { false }
        case .none { true }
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
        case .less { true }
        case .equal, .greater { false }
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
        case .less { true }
        case .equal, .greater { false }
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
    planted.write(Path::new("std/table.nl"), table.as_bytes()).expect("the planted table writes");
    planted.write(Path::new("std/order/less.nl"), order.as_bytes()).expect("the planted order writes");
    planted.write(Path::new("std/order/notes.txt"), b"hash meta.address(< >)\n").expect("a non-nl file writes");
    assert_eq!(
        address_hashing_or_ordering(&planted, Path::new(STD_DIRECTORY)),
        ["std/order/less.nl:4", "std/order/less.nl:5", "std/table.nl:4"].map(str::to_owned),
        "the scan finds a hash and a less over meta.address, and neither an identity nor a file outside .nl"
    );
    assert_eq!(
        address_hashing_or_ordering(&RealFileSystem::new(), Path::new(STD_DIRECTORY)),
        Vec::<String>::new(),
        "no std code hashes or orders by address"
    );
}

/// The checkout's `std/`, every `.nl` under it.
const STD_DIRECTORY: &str = "std";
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
