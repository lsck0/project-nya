//! Layouts and niches: `?*T` and `?c_fn(...)` are one pointer with zero for `.none`, every other optional carries a
//! tag, and a pointer is never null, R-254.
//!
//! `crates/frontend/src/layout.rs`: vectors and matrices take the size of their lanes, three counted as four, and that
//! size as their alignment, R-045, R-199, read by compile time asserts over `meta.size_of`.
//!
//! Type layouts and niches, R-330, R-232: each program writes its values' bytes to standard output through C's
//! `write`, so the test reads the offsets, strides and niches the executable uses, and the addresses `std/arena`'s
//! pushes give; a constant's bytes come from the compile time interpreter's serializer, R-070, and equal the bytes the
//! executable builds at run time. Padding has no value, so only field bytes are compared.
//!
//! Type layouts, R-211, R-213, R-037, R-239: the sizes of packed booleans, of union tags and enum backing integers,
//! read through `meta.size_of` in a built program, and the tag numbers a nominal and an anonymous union's values
//! carry, written to standard output through C's `write`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::check::{Type, type_name};
use frontend::database::{Database, SourceText};
use frontend::lang::Scalar;
use frontend::layout::LayoutKind;
use fuzz::differential::constant_interpret;
use harness::sim::{Platform, Random, Seed, SimulatedConsole};

use super::check::{
    SOURCE_PATH, algebraic_build_run, algebraic_reports, assert_bytes, check_run, codes_and_lines, no_diagnostic,
    one_error_at, platform_with_std, program_built_run,
};
use super::database::{database_of, declared};
use super::meta::{assert_one_error_on_needle, check_lines};

const OPTIONAL_SIZES: &str = "\
scope main;

const meta := scope \"std/meta\";

const POINTER_BYTES := meta.size_of(*u32);
const OPTIONAL_POINTER_BYTES := meta.size_of(?*u32);
const OPTIONAL_WRITING_POINTER_BYTES := meta.size_of(?*mut u32);
const WORD_BYTES := meta.size_of(u64);
const OPTIONAL_WORD_BYTES := meta.size_of(?u64);
const OPTIONAL_FUNCTION_BYTES := meta.size_of(?c_fn(value: s32) -> s32);
const SLICE_BYTES := meta.size_of(Slice(*u32));
const OPTIONAL_SLICE_BYTES := meta.size_of(?Slice(*u32));

const main := fn() {
    assert OPTIONAL_POINTER_BYTES == POINTER_BYTES;
    assert OPTIONAL_WRITING_POINTER_BYTES == POINTER_BYTES;
    assert OPTIONAL_FUNCTION_BYTES == POINTER_BYTES;
    assert OPTIONAL_WORD_BYTES > WORD_BYTES;
    assert OPTIONAL_SLICE_BYTES > SLICE_BYTES;
};
";

#[test]
fn r254_optional_pointer_is_one_pointer_and_other_optionals_carry_a_tag() {
    assert_eq!(check_lines(OPTIONAL_SIZES), (0, Vec::new()), "?*T costs nothing over *T:\n{OPTIONAL_SIZES}");
    let refuted = OPTIONAL_SIZES
        .replace("assert OPTIONAL_POINTER_BYTES == POINTER_BYTES;", "assert OPTIONAL_POINTER_BYTES > POINTER_BYTES;");
    assert_one_error_on_needle(&refuted, "assert OPTIONAL_POINTER_BYTES > POINTER_BYTES;", "?*T has no tag");
    let refuted = OPTIONAL_SIZES
        .replace("assert OPTIONAL_FUNCTION_BYTES == POINTER_BYTES;", "assert OPTIONAL_FUNCTION_BYTES > POINTER_BYTES;");
    assert_one_error_on_needle(&refuted, "assert OPTIONAL_FUNCTION_BYTES > POINTER_BYTES;", "?c_fn(...) has no tag");
}

const ABSENT_BY_PATTERN: &str = "\
scope main;

const target_read := fn(target: ?*u32) -> u32 {
    return switch target {
        case .some(pointer): { *pointer };
        case .none: { 0 };
    };
};

const main := fn() {
    let value: u32 = 5;
    let found := target_read(&value);
    let missing := target_read(.none);
};
";

#[test]
fn r254_absent_pointer_is_read_by_pattern_and_never_made_from_an_integer() {
    assert_eq!(check_lines(ABSENT_BY_PATTERN), (0, Vec::new()), "?*T is read by pattern:\n{ABSENT_BY_PATTERN}");
    let bare_read = "scope main;\n\nconst target_read := fn(target: ?*u32) -> u32 {\n    return *target;\n};\n";
    assert_one_error_on_needle(bare_read, "return *target;", "an optional pointer is never read as a bare one");
    let from_integer = "scope main;\n\nconst Target := *u32;\n\nconst target_make := fn(address: u64) -> Target {\n    return Target.(address);\n};\n";
    assert_one_error_on_needle(
        from_integer,
        "return Target.(address);",
        "an integer becomes a pointer only through std/mmio",
    );
    let null_bare = "scope main;\n\nconst main := fn() {\n    let target: *u32 = .none;\n};\n";
    assert_one_error_on_needle(null_bare, "let target: *u32 = .none;", "a bare pointer is never absent");
}

const SIZES: &str = "scope main;

const meta := scope \"std/meta\";

const VectorAfterByte := struct {
    tag: u8;
    lanes: f32x3;
};

const PackedAfterByte := struct {
    tag: u8;
    lanes: f32[3];
};

const WideAfterByte := struct {
    tag: u8;
    lanes: f32x8;
};

const MatrixAfterByte := struct {
    tag: u8;
    columns: f32x3x3;
};

const main := fn() {
    assert meta.size_of(f32x3) == 16;
    assert meta.size_of(VectorAfterByte) == 32;
    assert meta.size_of(f32[3]) == 12;
    assert meta.size_of(PackedAfterByte) == 16;
    assert meta.size_of(f32x8) == 32;
    assert meta.size_of(WideAfterByte) == 64;
    assert meta.size_of(f32x3x3) == 48;
    assert meta.size_of(MatrixAfterByte) == 64;
    assert meta.size_of(f32x4x4) == 64;
    assert meta.size_of(f64x3x3) == 96;
    assert meta.size_of(u8x2) == 2;
    assert meta.size_of(u8x3) == 4;
    assert meta.size_of(u8x64) == 64;
    assert meta.size_of(s16x32) == 64;
    assert meta.size_of(u32x16) == 64;
    assert meta.size_of(f32x16) == 64;
    assert meta.size_of(f64x8) == 64;
    assert meta.size_of(f16x4) == 8;
};
";

#[test]
fn r045_vectors_take_their_lanes_size_three_counted_as_four() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, SIZES, "every size and alignment of R-045 holds");
    let packed = SIZES.replace("meta.size_of(f32x3) == 16", "meta.size_of(f32x3) == 12");
    one_error_at(&platform, &packed, "meta.size_of(f32x3) == 12");
    let unaligned = SIZES.replace("meta.size_of(WideAfterByte) == 64", "meta.size_of(WideAfterByte) == 36");
    one_error_at(&platform, &unaligned, "meta.size_of(WideAfterByte) == 36");
}

/// The 1-based line and column of the first occurrence of `needle` in `source`.
fn needle_site(source: &str, needle: &str) -> (usize, usize) {
    let offset = source.find(needle).unwrap_or_else(|| panic!("the program holds {needle:?}"));
    let line_start = source[..offset].rfind('\n').map_or(0, |newline| newline + 1);
    (1 + source[..offset].matches('\n').count(), 1 + source[line_start..offset].chars().count())
}

const PLAIN_SOURCE: &str = "scope main;

const Mixed := struct {
    tag: u8;
    value: u32;
    flag: u8;
    wide: u64;
    short: u16;
};

const PAIR: Mixed[2] = .{
    .{ tag = 0x41, value = 0x45444342, flag = 0x46, wide = 0x4E4D4C4B4A494847, short = 0x504F },
    .{ tag = 0x61, value = 0x65646362, flag = 0x66, wide = 0x6E6D6C6B6A696867, short = 0x706F },
};

@c_import(.{ symbol = \"write\" })
const mixed_write: fn(descriptor: s32, values: *Mixed[2], count: u64) -> s64;

const main := fn() {
    let built: Mixed[2] = .{
        .{ tag = 0x41, value = 0x45444342, flag = 0x46, wide = 0x4E4D4C4B4A494847, short = 0x504F },
        .{ tag = 0x61, value = 0x65646362, flag = 0x66, wide = 0x6E6D6C6B6A696867, short = 0x706F },
    };
    mixed_write(1, &PAIR, 64);
    mixed_write(1, &built, 64);
};
";

#[test]
fn r330_plain_struct_in_declaration_order_with_c_padding() {
    let output = program_built_run("r330_plain", PLAIN_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout.len(), 128, "two writes of two 32-byte elements");
    for (start, what) in [(0, "the constant"), (64, "the run time value")] {
        for (element, letters) in [(0, b"ABCDEFGHIJKLMNOP"), (32, b"abcdefghijklmnop")] {
            let base = start + element;
            assert_bytes(&output.stdout, base, &letters[0..1], &format!("{what}: tag at 0"));
            assert_bytes(&output.stdout, base + 4, &letters[1..5], &format!("{what}: value at 4"));
            assert_bytes(&output.stdout, base + 8, &letters[5..6], &format!("{what}: flag at 8"));
            assert_bytes(&output.stdout, base + 16, &letters[6..14], &format!("{what}: wide at 16"));
            assert_bytes(&output.stdout, base + 24, &letters[14..16], &format!("{what}: short at 24"));
        }
    }
}

/// 65 `b1` fields then a `u8`: the first 64 fill a `u64` at 0, the 65th starts a `u8` word at 8, the marker follows.
fn wide_bits_source() -> String {
    let mut text = "scope main;\n\nconst Wide := struct {\n".to_owned();
    for bit in 0..65 {
        writeln!(text, "    bit_{bit}: b1;").expect("a String writes");
    }
    text.push_str("    marker: u8;\n};\n\n");
    text.push_str("@c_import(.{ symbol = \"write\" })\nconst wide_write: fn(descriptor: s32, value: *Wide[2], count: u64) -> s64;\n\n");
    text.push_str("const main := fn() {\n    let wide: Wide[2] = .{\n");
    for (marker, inverted) in [("0x5A", false), ("0x7A", true)] {
        let fields: Vec<String> = (0..65).map(|bit| format!("bit_{bit} = {}", (bit % 3 == 0) != inverted)).collect();
        writeln!(text, "        .{{ {}, marker = {marker} }},", fields.join(", ")).expect("a String writes");
    }
    text.push_str("    };\n    wide_write(1, &wide, 32);\n};\n");
    text
}

const SWITCHES_SOURCE: &str = "scope main;

const Switches := struct {
    first: b1;
    count: u16;
    second: b1;
    third: b1;
};

@c_import(.{ symbol = \"write\" })
const switches_write: fn(descriptor: s32, value: *Switches[2], count: u64) -> s64;

const main := fn() {
    let switches: Switches[2] = .{
        .{ first = true, count = 0x4241, second = false, third = true },
        .{ first = false, count = 0x6261, second = true, third = true },
    };
    switches_write(1, &switches, 8);
};
";

#[test]
fn r330_b1_fields_fill_one_word_from_bit_zero() {
    let output = program_built_run("r330_switches", SWITCHES_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout.len(), 8, "a u8 word, the u16 at 2, a stride of 4");
    assert_eq!(output.stdout[0] & 0b111, 0b101, "first at bit 0, second at 1, third at 2");
    assert_bytes(&output.stdout, 2, b"AB", "count after the word");
    assert_eq!(output.stdout[4] & 0b111, 0b110, "the second element's word");
    assert_bytes(&output.stdout, 6, b"ab", "the second element's count");
    let output = program_built_run("r330_wide_bits", &wide_bits_source());
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout.len(), 32, "a u64 word, a u8 word, the marker, padded to 16");
    let pattern: u64 = (0..64).filter(|bit| bit % 3 == 0).map(|bit| 1_u64 << bit).sum();
    for (start, word, last, marker) in [(0, pattern, 0, 0x5A), (16, !pattern, 1, 0x7A)] {
        assert_bytes(&output.stdout, start, &word.to_le_bytes(), "bits 0 to 63 in one u64 from bit 0");
        assert_eq!(output.stdout[start + 8] & 1, last, "the 65th b1 starts a new word at 8");
        assert_eq!(output.stdout[start + 9], marker, "the marker after the second word");
    }
}

const UNION_SOURCE: &str = "scope main;

const Pair := union {
    small: u8;
    wide: u64;
};

@niche(3)
const Index := distinct u64;

@niche(0)
const Handle := struct {
    slot: u32;
    generation: u32;
};

const BYTE: u8 = 7;

@c_import(.{ symbol = \"write\" })
const pairs_write: fn(descriptor: s32, value: *Pair[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const options_write: fn(descriptor: s32, value: *(?u32)[3], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const pointers_write: fn(descriptor: s32, value: *(?*u8)[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const indexes_write: fn(descriptor: s32, value: *(?Index)[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const handles_write: fn(descriptor: s32, value: *(?Handle)[2], count: u64) -> s64;

const main := fn() {
    let pairs: Pair[2] = .{ .small(0x41), .wide(0x4847464544434241) };
    let options: (?u32)[3] = .{ .none, .some(0x44434241), .some(0) };
    let pointers: (?*u8)[2] = .{ .none, .some(&BYTE) };
    let indexes: (?Index)[2] = .{ .none, .some(7) };
    let handles: (?Handle)[2] = .{ .none, .some(.{ slot = 9, generation = 2 }) };
    pairs_write(1, &pairs, 32);
    options_write(1, &options, 24);
    pointers_write(1, &pointers, 16);
    indexes_write(1, &indexes, 16);
    handles_write(1, &handles, 16);
};
";

#[test]
fn r330_union_tag_then_payload_and_the_only_niches() {
    let output = program_built_run("r330_unions", UNION_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 104, "every write is whole");
    assert_bytes(bytes, 0, &[0], "the tag of `small`, the first variant");
    assert_bytes(bytes, 8, b"A", "the payload area at the largest payload alignment");
    assert_bytes(bytes, 16, &[1], "the tag of `wide`, a stride of 16");
    assert_bytes(bytes, 24, b"ABCDEFGH", "every payload at one offset");
    assert_ne!(bytes[32], bytes[40], "?u32 `.none` and `.some` differ in their one-byte tag, a stride of 8");
    assert_bytes(bytes, 44, b"ABCD", "the payload at 4");
    assert_eq!(bytes[48], bytes[40], "`.some(0)` carries the tag of `.some`, never that of `.none`");
    assert_bytes(bytes, 52, &[0; 4], "and its zero payload");
    assert_bytes(bytes, 56, &[0; 8], "?*u8 `.none` is the null address, one pointer wide");
    assert!(bytes[64..72].iter().any(|byte| *byte != 0), "?*u8 `.some` is the pointer");
    assert_bytes(bytes, 72, &3_u64.to_le_bytes(), "?Index `.none` is the declared niche, no tag");
    assert_bytes(bytes, 80, &7_u64.to_le_bytes(), "?Index `.some(7)` is the value");
    assert_bytes(bytes, 88, &0_u32.to_le_bytes(), "?Handle `.none` is the first field's niche");
    assert_bytes(bytes, 96, &9_u32.to_le_bytes(), "?Handle `.some` keeps slot");
    assert_bytes(bytes, 100, &2_u32.to_le_bytes(), "and generation, no tag");
}

/// The first line `program_run`'s executable for `case` wrote to standard error: a trap names its kind and the
/// site of `needle` in `source`, R-121.
fn trap_line_assert(case: &str, source: &str, needle: &str, what: &str) {
    let output = program_built_run(case, source);
    assert_eq!(output.code, Some(101), "{what}: a trap exits 101: {}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("frontend").join(case).join("main.nl");
    let (line, column) = needle_site(source, needle);
    let expected = format!("trap: tag at {}:{line}:{column}", path.display());
    assert_eq!(stderr.lines().next(), Some(expected.as_str()), "{what}: {stderr}");
}

#[test]
fn r330_constructing_the_niche_value_traps_with_tag() {
    let distinct = "scope main;

@niche(3)
const Index := distinct u64;

@c_import
const strlen: fn(bytes: *u8) -> u64;

const main := fn() {
    let length := strlen(\"abc\");
    let index := Index.(length);
};
";
    trap_line_assert("r330_niche_trap", distinct, "Index.(length)", "a distinct integer built from its niche");
    let structure = "scope main;

@niche(0)
const Slot := struct {
    index: u64;
    generation: u32;
};

@c_import
const strlen: fn(bytes: *u8) -> u64;

const main := fn() {
    let length := strlen(\"\");
    let slot: Slot = .{ index = length, generation = 2 };
};
";
    trap_line_assert(
        "r330_niche_trap_struct",
        structure,
        ".{ index = length",
        "a struct whose first field is built as its niche, at the literal",
    );
}

const ALIGN_SOURCE: &str = "scope main;

@align(64)
const Line := struct {
    value: u32;
};

const Holder := struct {
    tag: u8;
    @align(64) line: u32;
    after: u8;
};

@c_import(.{ symbol = \"write\" })
const lines_write: fn(descriptor: s32, value: *Line[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const holders_write: fn(descriptor: s32, value: *Holder[2], count: u64) -> s64;

const main := fn() {
    let lines: Line[2] = .{ .{ value = 0x44434241 }, .{ value = 0x64636261 } };
    let holders: Holder[2] = .{
        .{ tag = 0x41, line = 0x45444342, after = 0x46 },
        .{ tag = 0x61, line = 0x65646362, after = 0x66 },
    };
    lines_write(1, &lines, 128);
    holders_write(1, &holders, 256);
};
";

#[test]
fn r232_align_on_a_type_and_a_field_sets_its_alignment() {
    let output = program_built_run("r232_align", ALIGN_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 384, "every write is whole");
    assert_bytes(bytes, 0, b"ABCD", "an @align(64) type's first element");
    assert_bytes(bytes, 64, b"abcd", "its second element 64 bytes on");
    for (base, letters) in [(128, b"ABCDEF"), (256, b"abcdef")] {
        assert_bytes(bytes, base, &letters[0..1], "the tag at 0");
        assert_bytes(bytes, base + 64, &letters[1..5], "the @align(64) field at 64");
        assert_bytes(bytes, base + 68, &letters[5..6], "the next field after it, a stride of 128");
    }
}

const ARENA_ALIGN_SOURCE: &str = "scope main;

const arena := scope \"std/arena\";

@align(64)
const Line := struct {
    value: u32;
};

@c_import(.{ symbol = \"write\" })
const address_write: fn(descriptor: s32, value: **Line, count: u64) -> s64;

const lines_place := fn(memory: *mut arena.Arena) {
    let byte := switch memory.push_slice(u8, 1) {
        case .value(pushed): { pushed };
        case .error(_): { return; };
    };
    let lines := switch memory.push_slice(Line, 2) {
        case .value(pushed): { pushed };
        case .error(_): { return; };
    };
    let first := &lines[0];
    let second := &lines[1];
    address_write(1, &first, 8);
    address_write(1, &second, 8);
};

const main := fn() {
    let mut memory := switch arena.Arena.create(.{ capacity_bytes = 4096 }) {
        case .value(created): { created };
        case .error(_): { return; };
    };
    lines_place(&mut memory);
    memory.destroy();
};
";

#[test]
fn r232_arenas_honour_align_on_a_type() {
    let output = program_built_run("r232_arena_align", ARENA_ALIGN_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout.len(), 16, "both pushes succeed and both addresses are written");
    let address = |start: usize| u64::from_le_bytes(output.stdout[start..start + 8].try_into().expect("eight bytes"));
    let (first, second) = (address(0), address(8));
    assert_eq!(first % 64, 0, "an @align(64) element pushed after one byte starts on a 64-byte boundary: {first:#x}");
    assert_eq!(second - first, 64, "the second element 64 bytes on, the type's stride");
}

const PAYLOAD_BITS_SOURCE: &str = "scope main;

const Bits := struct {
    first: b1;
    second: b1;
    third: b1;
};

const Choice := union {
    bits: Bits;
    on: b1;
    wide: u32;
};

@c_import(.{ symbol = \"write\" })
const choices_write: fn(descriptor: s32, value: *Choice[3], count: u64) -> s64;

const main := fn() {
    let choices: Choice[3] = .{ .bits(.{ first = true, second = false, third = true }), .on(true), .wide(0x44434241) };
    choices_write(1, &choices, 24);
};
";

#[test]
fn r330_union_payloads_pack_b1_parts_from_bit_zero() {
    let output = program_built_run("r330_payload_bits", PAYLOAD_BITS_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 24, "a tag, the payload area at 4, a stride of 8");
    assert_bytes(bytes, 0, &[0], "the tag of `bits`");
    assert_eq!(bytes[4] & 0b111, 0b101, "the payload's b1 parts in one word from bit 0");
    assert_bytes(bytes, 8, &[1], "the tag of `on`");
    assert_eq!(bytes[12] & 1, 1, "a b1 payload at bit 0 of the payload area");
    assert_bytes(bytes, 16, &[2], "the tag of `wide`");
    assert_bytes(bytes, 20, b"ABCD", "the largest payload fills the area");
}

const PACKED_SOURCE: &str = "scope main;

@layout(.packed)
const Packed := struct {
    small: u8;
    wide: u64;
    other: u8;
};

const Plain := struct {
    small: u8;
    wide: u64;
    other: u8;
};

@c_import(.{ symbol = \"write\" })
const packed_write: fn(descriptor: s32, value: *Packed[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const plain_write: fn(descriptor: s32, value: *Plain[2], count: u64) -> s64;

const main := fn() {
    let packed: Packed[2] = .{
        .{ small = 0x61, wide = 0x4847464544434241, other = 0x62 },
        .{ small = 0x63, wide = 0x5048474645444342, other = 0x64 },
    };
    let plain: Plain[2] = .{
        .{ small = 0x61, wide = 0x4847464544434241, other = 0x62 },
        .{ small = 0x63, wide = 0x5048474645444342, other = 0x64 },
    };
    packed_write(1, &packed, 32);
    plain_write(1, &plain, 48);
};
";

#[test]
fn r330_layout_packed_is_the_only_reordering() {
    let output = program_built_run("r330_packed", PACKED_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 80, "a packed stride of 16, a plain one of 24");
    for (base, wide, small, other) in [(0, b"ABCDEFGH", 0x61, 0x62), (16, b"BCDEFGHP", 0x63, 0x64)] {
        let element = &bytes[base..base + 16];
        let at = [0, 8].into_iter().find(|offset| &element[*offset..*offset + 8] == wide);
        let at = at.unwrap_or_else(|| panic!("the packed u64 sits aligned at 0 or 8: {element:?}"));
        let rest = &element[8 - at..16 - at];
        assert!(
            rest[..2] == [small, other] || rest[..2] == [other, small],
            "the two u8 fields share the rest: {rest:?}"
        );
    }
    for (base, wide, small, other) in [(32, b"ABCDEFGH", 0x61, 0x62), (56, b"BCDEFGHP", 0x63, 0x64)] {
        assert_bytes(bytes, base, &[small], "an unmarked struct keeps declaration order: small at 0");
        assert_bytes(bytes, base + 8, wide, "wide at 8");
        assert_bytes(bytes, base + 16, &[other], "other at 16");
    }
}

const TYPE_INFO_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

const Mixed := struct {
    tag: u8;
    value: u32;
    flag: u8;
    wide: u64;
    short: u16;
};

@align(64)
const Line := struct {
    value: u32;
};

const Holder := struct {
    tag: u8;
    @align(64) line: u32;
    after: u8;
};

const Pair := union {
    small: u8;
    wide: u64;
};

@niche(3)
const Index := distinct u64;

const layout_read := fn() -> u64[12] {
    let mixed := meta.type_info(Mixed);
    let line := meta.type_info(Line);
    let holder := meta.type_info(Holder);
    let pair := meta.type_info(Pair);
    return .{
        mixed.size,
        mixed.alignment,
        mixed.fields[1].offset,
        mixed.fields[3].offset,
        line.size,
        line.alignment,
        holder.fields[1].offset,
        holder.size,
        pair.size,
        pair.alignment,
        meta.type_info(?u32).size,
        meta.type_info(?Index).size,
    };
};

const AT_COMPILE_TIME: u64[12] = layout_read();

@c_import(.{ symbol = \"write\" })
const words_write: fn(descriptor: s32, value: *u64[12], count: u64) -> s64;

const main := fn() {
    let at_run_time := layout_read();
    words_write(1, &AT_COMPILE_TIME, 96);
    words_write(1, &at_run_time, 96);
};
";

/// The golden `type_info` words of `TYPE_INFO_SOURCE` per target of R-012: the size, alignment and two offsets of
/// `Mixed`, the size and alignment of the `@align(64)` `Line`, the `@align(64)` field's offset and the size of
/// `Holder`, the size and alignment of the union `Pair`, and the sizes of `?u32` and of `?Index` over its niche. Every
/// target is 64-bit and little-endian and lays out by R-330, so every row is the same.
const TYPE_INFO_GOLDEN: &[(&str, [u64; 12])] = &[
    ("x86_64-linux", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("aarch64-linux", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("riscv64-linux", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("x86_64-none", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("aarch64-none", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("riscv64-none", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("aarch64-android", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("x86_64-android", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("riscv64-android", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("x86_64-windows", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("aarch64-windows", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
    ("wasm64-web", [32, 8, 4, 16, 64, 64, 64, 128, 16, 8, 8, 8]),
];

fn words_bytes(words: &[u64]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[test]
fn r330_type_info_golden_on_every_target_the_interpreter_equal_to_native() {
    let output = program_built_run("r330_type_info", TYPE_INFO_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("frontend").join("r330_type_info").join("main.nl");
    let platform = Platform::real();
    for (target, words) in TYPE_INFO_GOLDEN {
        let bytes = constant_interpret(&platform, &source_path, target, "AT_COMPILE_TIME")
            .unwrap_or_else(|error| panic!("the interpreter evaluates AT_COMPILE_TIME for {target}: {error}"));
        assert_eq!(bytes, words_bytes(words), "type_info by the compile time interpreter for {target}");
    }
    let host = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    let (_, words) = TYPE_INFO_GOLDEN
        .iter()
        .find(|(target, _)| *target == host)
        .unwrap_or_else(|| panic!("the host {host} is a target of R-012"));
    let expected = words_bytes(words);
    assert_eq!(output.stdout.len(), 192, "two writes of twelve words");
    assert_bytes(&output.stdout, 0, &expected, "the constant the interpreter built, in the host executable");
    assert_bytes(&output.stdout, 96, &expected, "type_info read at run time, native on the host");
}

const TUPLE_BITS_SOURCE: &str = "scope main;

@c_import(.{ symbol = \"write\" })
const tuples_write: fn(descriptor: s32, value: *(b1, u16, b1, b1)[2], count: u64) -> s64;

const main := fn() {
    let tuples: (b1, u16, b1, b1)[2] = .{ (true, 0x4241, false, true), (false, 0x6261, true, true) };
    tuples_write(1, &tuples, 8);
};
";

#[test]
fn r330_tuples_pack_b1_parts_from_bit_zero() {
    let output = program_built_run("r330_tuple_bits", TUPLE_BITS_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 8, "a u8 word, the u16 at 2, a stride of 4");
    assert_eq!(bytes[0] & 0b111, 0b101, "parts 0, 2 and 3 at bits 0, 1 and 2 of one word at the first b1's offset");
    assert_bytes(bytes, 2, b"AB", "the u16 part after the word");
    assert_eq!(bytes[4] & 0b111, 0b110, "the second element's word");
    assert_bytes(bytes, 6, b"ab", "the second element's u16 part");
}

const ANONYMOUS_UNION_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";
const error := scope \"std/error\";

@c_import(.{ symbol = \"write\" })
const words_write: fn(descriptor: s32, value: *u64[4], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const choice_write: fn(descriptor: s32, value: *union { small: u8; wide: u32; }, count: u64) -> s64;

const main := fn() {
    let choice: union { small: u8; wide: u32; } = .wide(0x44434241);
    let choice_info := meta.type_info(union { small: u8; wide: u32; });
    let trace_info := meta.type_info(error.Trace);
    let words: u64[4] = .{ choice_info.size, choice_info.alignment, trace_info.size, trace_info.alignment };
    words_write(1, &words, 32);
    choice_write(1, &choice, 8);
};
";

#[test]
fn r330_anonymous_union_then_its_trace_padded_to_the_largest_alignment() {
    let output = program_built_run("r330_anonymous_union", ANONYMOUS_UNION_SOURCE);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 40, "four words, then the tag and the payload area of the union");
    let word = |index: usize| u64::from_le_bytes(bytes[index * 8..index * 8 + 8].try_into().expect("eight bytes"));
    let (size, alignment, trace_size, trace_alignment) = (word(0), word(1), word(2), word(3));
    assert!(trace_size > 0, "error.Trace takes bytes in the layout: {trace_size}");
    let trace_offset = 8_u64.next_multiple_of(trace_alignment);
    assert_eq!(alignment, trace_alignment.max(4), "the largest alignment of the tag, the payloads and the trace");
    assert_eq!(size, (trace_offset + trace_size).next_multiple_of(alignment), "the trace after the payload area");
    assert_bytes(bytes, 32, &[1], "the tag of `wide`, numbered in sorted name order after `small`");
    assert_bytes(bytes, 36, b"ABCD", "the payload area at the largest payload alignment");
}

// ------------------------------------------------------------------------- P6's union tags and packed booleans

/// `count` names `<prefix>0;` to `<prefix><count - 1>;`, each on its own line, the variants or values of a
/// generated union or enum.
fn names_listed(prefix: &str, count: usize) -> String {
    (0..count).map(|index| format!("    {prefix}{index};\n")).collect()
}

#[test]
fn r239_b1_fields_and_arrays_pack_into_bits() {
    let switches: String = (0..32).map(|index| format!("    switch_{index}: b1;\n")).collect();
    let source = format!(
        r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {{
    if holds {{
        io.println(label);
    }} else {{
        io.println("wrong");
    }}
}};

const Panel := struct {{
{switches}}};

const Tile := struct {{
    visible: b1;
    solid: b1;
    selected: b1;
    height: u8;
}};

const main := fn() {{
    report(meta.size_of(Panel) == 4, "thirty two b1 fields are four bytes");
    report(meta.size_of(Tile) == 2, "three b1 fields share one byte beside a u8");
    report(meta.size_of(b1[64]) == 8, "b1[64] packs into eight bytes");
    report(meta.size_of(b1[8]) == 1, "b1[8] packs into one byte");
}};
"#
    );
    algebraic_reports(
        "r239_packing",
        &source,
        &[
            "thirty two b1 fields are four bytes",
            "three b1 fields share one byte beside a u8",
            "b1[64] packs into eight bytes",
            "b1[8] packs into one byte",
        ],
    );
}

#[test]
fn r211_union_tag_is_stated_or_the_smallest_integer_that_fits() {
    let full = names_listed("variant_", 256);
    let over = names_listed("variant_", 257);
    let source = format!(
        r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {{
    if holds {{
        io.println(label);
    }} else {{
        io.println("wrong");
    }}
}};

const Small := union {{
    first;
    second;
    third;
}};

const Stated := union u16 {{
    first;
    second;
}};

const Wide := union u32 {{
    first;
    second;
}};

const Full := union {{
{full}}};

const Over := union {{
{over}}};

const main := fn() {{
    report(meta.size_of(Small) == 1, "three variants take a u8 tag");
    report(meta.size_of(Stated) == 2, "union u16 states a u16 tag");
    report(meta.size_of(Wide) == 4, "union u32 states a u32 tag");
    report(meta.size_of(Full) == 1, "256 variants still fit a u8 tag");
    report(meta.size_of(Over) == 2, "257 variants take a u16 tag");
}};
"#
    );
    algebraic_reports(
        "r211_tags",
        &source,
        &[
            "three variants take a u8 tag",
            "union u16 states a u16 tag",
            "union u32 states a u32 tag",
            "256 variants still fit a u8 tag",
            "257 variants take a u16 tag",
        ],
    );
}

#[test]
fn r037_enum_backing_is_stated_or_the_smallest_unsigned_that_holds_its_values() {
    let full = names_listed("value_", 256);
    let over = names_listed("value_", 257);
    let source = format!(
        r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {{
    if holds {{
        io.println(label);
    }} else {{
        io.println("wrong");
    }}
}};

const Small := enum {{
    first;
    second;
    third;
}};

const Stated := enum u16 {{
    first;
    second;
}};

const Full := enum {{
{full}}};

const Over := enum {{
{over}}};

const Sparse := enum {{
    low;
    high = 300;
}};

const Large := enum {{
    huge = 65536;
}};

const Offset := enum s8 {{
    below = -1;
    level;
}};

const main := fn() {{
    report(meta.size_of(Small) == 1, "three values take a u8");
    report(meta.size_of(Stated) == 2, "enum u16 states its integer");
    report(meta.size_of(Full) == 1, "values 0 to 255 fit a u8");
    report(meta.size_of(Over) == 2, "the value 256 takes a u16");
    report(meta.size_of(Sparse) == 2, "the value 300 takes a u16");
    report(meta.size_of(Large) == 4, "the value 65536 takes a u32");
    report(meta.size_of(Offset) == 1, "enum s8 states a signed integer");
}};
"#
    );
    algebraic_reports(
        "r037_backing",
        &source,
        &[
            "three values take a u8",
            "enum u16 states its integer",
            "values 0 to 255 fit a u8",
            "the value 256 takes a u16",
            "the value 300 takes a u16",
            "the value 65536 takes a u32",
            "enum s8 states a signed integer",
        ],
    );
}

#[test]
fn r037_nominal_union_tags_number_in_declaration_order() {
    let source = r#"scope main;

const Turn := union {
    gamma;
    alpha;
    beta;
};

@c_import(.{ library = "c", symbol = "write" })
const turn_write: fn(descriptor: s32, value: *Turn, count: u64) -> s64;

const main := fn() {
    let first: Turn = .gamma;
    let second: Turn = .alpha;
    let third: Turn = .beta;
    turn_write(1, &first, 1);
    turn_write(1, &second, 1);
    turn_write(1, &third, 1);
};
"#;
    let output = algebraic_build_run("r037_nominal_tags", source);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, [0, 1, 2], "gamma, alpha and beta are tags 0, 1 and 2, as declared");
}

#[test]
fn r213_anonymous_union_tags_number_in_sorted_name_order() {
    let source = r#"scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c", symbol = "write" })
const letter_write: fn(descriptor: s32, value: *union { gamma; alpha; beta; }, count: u64) -> s64;

const main := fn() {
    let size := meta.size_of(union { gamma; alpha; beta; });
    let first: union { gamma; alpha; beta; } = .gamma;
    let second: union { gamma; alpha; beta; } = .alpha;
    let third: union { gamma; alpha; beta; } = .beta;
    letter_write(1, &first, size);
    letter_write(1, &second, size);
    letter_write(1, &third, size);
};
"#;
    let output = algebraic_build_run("r213_anonymous_tags", source);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout.len() % 3, 0, "three values of one size: {:?}", output.stdout);
    let size = output.stdout.len() / 3;
    let tags = (output.stdout[size], output.stdout[2 * size], output.stdout[0]);
    assert_eq!(
        tags,
        (0, 1, 2),
        "the tag, at offset 0 by R-330, numbers alpha, beta and gamma 0, 1 and 2, sorted by name: {:?}",
        output.stdout
    );
}

const CORE_LAYOUTS: &str = "scope main;

const Pair := struct {
    first: u8;
    second: Inner;
    third: *Pair;
    fourth: fn(value: u8) -> u8;
};

const Inner := struct {
    wide: u32;
    narrow: u8;
};

const Empty := struct {};
const Never := union {};
";

#[test]
fn a_declared_type_lies_as_its_fields_do() {
    let database = database_of(CORE_LAYOUTS);
    let layout = database.type_layout(Type::named(&database, declared(&database, "Pair")));
    assert_eq!((layout.size, layout.align), (40, 8), "the function value after 24 bytes is two words, R-053");
    assert_eq!(layout.kind, LayoutKind::Struct { offsets: vec![0, 4, 16, 24] });
    for (name, kind) in [("Empty", LayoutKind::Empty), ("Never", LayoutKind::Never)] {
        let written = Type::named(&database, declared(&database, name));
        let layout = database.type_layout(written);
        assert_eq!((layout.size, layout.align, &layout.kind), (0, 1, &kind));
        assert_eq!(type_name(&database, written), name);
    }
    let byte = database.type_layout(Type::scalar(Scalar::U8));
    assert_eq!((byte.size, byte.align, &byte.kind), (1, 1, &LayoutKind::Scalar(Scalar::U8)));
}

/// A tuple's parts lie as a struct's fields of the same types do, R-330.
#[test]
fn a_tuple_lies_as_a_struct_of_its_parts_does() {
    let database = database_of(CORE_LAYOUTS);
    let named = |name: &str| Type::named(&database, declared(&database, name));
    let byte = Type::scalar(Scalar::U8);
    let layout_of = |parts: &[Type]| database.type_layout(Type::tuple(&database, parts));
    let mixed = layout_of(&[byte, named("Inner"), byte, Type::scalar(Scalar::U64)]);
    assert_eq!((mixed.size, mixed.align), (24, 8));
    assert_eq!(mixed.kind, LayoutKind::Struct { offsets: vec![0, 4, 12, 16] });
    let nested = layout_of(&[byte, Type::tuple(&database, &[byte, Type::scalar(Scalar::U16)])]);
    assert_eq!((nested.size, nested.align), (6, 2));
    assert_eq!(nested.kind, LayoutKind::Struct { offsets: vec![0, 2] });
    let without_bytes = layout_of(&[named("Empty"), named("Empty")]);
    assert_eq!((without_bytes.size, without_bytes.align), (0, 1));
    assert_eq!(layout_of(&[byte, named("Never")]).kind, LayoutKind::Never);
}

#[test]
fn a_type_holding_itself_by_value_has_no_layout_wherever_the_cycle_is_entered() {
    let source = "scope main;\n\nconst A := struct { b: B; };\nconst B := struct { a: A; };\n\
                  const Outside := struct { a: A; };\nconst Through := struct { a: *A; };\n";
    for (first, second) in [("A", "B"), ("B", "A"), ("Outside", "B")] {
        let database = database_of(source);
        for name in [first, second] {
            assert_eq!(
                database.type_layout(Type::named(&database, declared(&database, name))).kind,
                LayoutKind::Cyclic,
                "{name}, {first} first"
            );
        }
    }
    let database = database_of(source);
    let through = database.type_layout(Type::named(&database, declared(&database, "Through")));
    assert_eq!(through.kind, LayoutKind::Struct { offsets: vec![0] }, "a pointer ends the cycle");
}

/// `count` structs, the first of two `u64` and each later one of two of the one before it, so `T<i>` is 2^(4 + i) bytes.
fn doubling_structs(count: usize) -> String {
    let mut source = "scope main;\nconst T0 := struct { a: u64; b: u64; };\n".to_owned();
    for index in 1..count {
        let held = index - 1;
        let _ = writeln!(source, "const T{index} := struct {{ a: T{held}; b: T{held}; }};");
    }
    source
}

#[test]
fn a_type_past_the_largest_size_is_one_error_at_the_first_declaration_that_passes_it() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, doubling_structs(57).as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "T56 holds 2^60 bytes: {diagnostics:?}");
    let uses = "const f := fn(value: *T69) { };\nconst g := fn(value: T60) -> T60 {\n    return value;\n};\n\
                const Either := union {};\n";
    let (_, code, diagnostics) = check_run(&platform, format!("{}{uses}", doubling_structs(70)).as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0025".to_owned(), 59)], "T57 alone, never what holds it");
    assert_eq!(
        diagnostics[0]["message"], "`T57` is larger than a type may be, 2305843009213693951 bytes",
        "R-330 states the limit"
    );
}

/// Each value a function keeps on its stack, one of 2^32 bytes and then many that pass the limit together: the error is
/// the program's, at the function, from `nya check` and from `nya run` alike, never the environment's.
#[test]
fn a_frame_past_the_largest_is_one_error_at_its_function() {
    for function in [
        "const f := fn(value: T28) -> T28 {\n    let mut held := value;\n    return held;\n};\n",
        "const f := fn(value: *T28) -> T28 {\n    let held := f(value);\n    return held;\n};\n",
        "const f := fn(value: T26) {\n    let mut first := value;\n    let mut second := value;\n    first = second;\n};\n",
        "const f := fn(value: *T28) -> T28 {\n    let held := f(value);\n    return held;\n};\nconst waits := fn() {\n    let x := 1 + 2;\n};\n",
    ] {
        let source = format!("{}{function}\nconst main := fn() {{ }};\n", doubling_structs(29));
        for command in ["check", "run"] {
            let platform = platform_with_std(Seed(0));
            let console = Arc::new(SimulatedConsole::new());
            let platform = Platform { console: console.clone(), ..platform };
            platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
            let line = [command, SOURCE_PATH, "-format", "json"].map(str::to_owned);
            let code = cli::run(&line, &platform);
            let diagnostics: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|event| event["event"] == "diagnostic")
                .collect();
            assert_eq!(code, 1, "nya {command}: {diagnostics:?}");
            assert_eq!(codes_and_lines(&diagnostics), [("N0026".to_owned(), 31)], "nya {command}: {function}");
        }
    }
    let small = format!(
        "{}const f := fn(value: *T28, held: T25) -> *T28 {{\n    let mut kept := held;\n    return value;\n}};\n\
         const passed := fn(value: T28) -> T28 {{\n    return value;\n}};\n\
         const taken := fn(value: *T28) -> T28 {{\n    return taken(value);\n}};\n",
        doubling_structs(29)
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), small.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a pointer to T28, 2^29 bytes and a call that takes the frame fit: {diagnostics:?}"
    );
}

#[test]
fn a_type_holding_one_past_the_largest_size_has_no_layout_and_no_function_over_it_lowers() {
    let uses = "const f := fn(value: T60) -> u8 {\n    return 1;\n};\n\
                const A := struct { big: T60; b: B; };\nconst B := struct { a: A; };\n";
    let database = database_of(&format!("{}{uses}", doubling_structs(70)));
    let kind = |name: &str| {
        let written = Type::named(&database, declared(&database, name));
        database.type_layout(written).kind.clone()
    };
    assert!(matches!(kind("T56"), LayoutKind::Struct { .. }));
    assert_eq!([kind("T57"), kind("T69")], [LayoutKind::TooLarge, LayoutKind::TooLarge]);
    assert_eq!([kind("A"), kind("B")], [LayoutKind::Cyclic, LayoutKind::Cyclic], "a cycle is found beside it");
    assert!(database.function_input(declared(&database, "f")).is_none());
}

/// The one file of `database_of` edited to `source`.
fn edited(database: &mut Database, source: &str) {
    database.apply_edit(&[PathBuf::from("/project/main.nl")], vec![SourceText::read(source.as_bytes().to_vec())]);
}

/// `T0` with one field of `innermost`, and `count` structs after it, each of the one before.
fn chained_structs(count: usize, innermost: &str) -> String {
    let mut source = format!("scope main;\nconst T0 := struct {{ held: {innermost}; }};\n");
    for index in 1..=count {
        let _ = writeln!(source, "const T{index} := struct {{ held: T{}; }};", index - 1);
    }
    source
}

/// A chain of 20,000 structs edited at its innermost, into a cycle and back: salsa asks each recorded answer again from
/// the first type asked, and no recursion over them may need a stack of their length.
#[test]
fn a_chain_of_structs_past_the_limit_answers_after_an_edit_as_a_fresh_program_does() {
    const COUNT: usize = 20_000;
    let answers = |database: &Database| {
        let kinds = ["T20000", "T10000", "T200", "T0"]
            .map(|name| database.type_layout(Type::named(database, declared(database, name))).kind.clone());
        let diagnostics = database.file_check_diagnostics(database.files()[0]);
        let codes: Vec<_> = diagnostics.iter().map(|found| (found.code, found.message.clone())).collect();
        (kinds, codes)
    };
    let mut database = database_of(&chained_structs(COUNT, "u64"));
    answers(&database);
    for innermost in ["u32", "T20000", "u8"] {
        let source = chained_structs(COUNT, innermost);
        edited(&mut database, &source);
        assert_eq!(answers(&database), answers(&database_of(&source)), "`T0` holds `{innermost}`");
    }
}

/// Four structs, each holding any of the four, one struct edited at a time and the layouts asked in another order: a
/// struct has none exactly when it holds itself or one that does, whatever the revision before held.
#[test]
fn an_edit_of_a_cycle_of_structs_answers_as_the_edited_program_does() {
    const STRUCTS: usize = 4;
    let mut random = Random::from_seed(Seed(0x6379_636c));
    let source_of = |held: &[u64; STRUCTS]| {
        let mut source = "scope main;\n".to_owned();
        for (index, parts) in held.iter().enumerate() {
            let fields = (0..STRUCTS).filter(|part| parts >> part & 1 == 1);
            let fields: String = fields.map(|part| format!(" f{part}: S{part};")).collect();
            let _ = writeln!(source, "const S{index} := struct {{ value: u8;{fields} }};");
        }
        source
    };
    for _ in 0..200 {
        let mut held = [0; STRUCTS].map(|_: u64| random.below(1 << STRUCTS));
        let mut database = database_of(&source_of(&held));
        for revision in 0..8 {
            // What each struct holds at any depth, a bit a struct.
            let mut reached = held;
            for through in 0..STRUCTS {
                for index in 0..STRUCTS {
                    if reached[index] >> through & 1 == 1 {
                        reached[index] |= reached[through];
                    }
                }
            }
            let on_cycle = |index: usize| reached[index] >> index & 1 == 1;
            let first = random.below(STRUCTS as u64) as usize;
            for index in (0..STRUCTS).map(|offset| (first + offset) % STRUCTS) {
                let cyclic =
                    on_cycle(index) || (0..STRUCTS).any(|part| reached[index] >> part & 1 == 1 && on_cycle(part));
                let written = Type::named(&database, declared(&database, &format!("S{index}")));
                let kind = database.type_layout(written).kind.clone();
                assert_eq!(kind == LayoutKind::Cyclic, cyclic, "S{index} at {revision} of\n{}", source_of(&held));
            }
            database.file_check_diagnostics(database.files()[0]);
            held[random.below(STRUCTS as u64) as usize] = random.below(1 << STRUCTS);
            edited(&mut database, &source_of(&held));
        }
    }
}
