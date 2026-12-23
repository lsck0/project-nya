//! `crates/backend/src/ir/opcode.rs`, R-347: the file declares no opcode COMPILER_SPEC's table lacks, and each row's
//! traps are among the traps the spec's row names.

use std::path::Path;

use backend::ir::opcode::{OPCODES, Opcode};
use harness::sim::{FileSystem, RealFileSystem};

const SPEC_PATH: &str = "docs/COMPILER_SPEC.md";
const TABLE_HEADER: &str = "| opcode ";

/// Each opcode name of the spec's table with its row's traps cell.
fn spec_rows() -> Vec<(String, String)> {
    let bytes = RealFileSystem::new().read(Path::new(SPEC_PATH)).expect("the compiler spec reads");
    let text = String::from_utf8(bytes).expect("the spec is UTF-8");
    let mut rows = Vec::new();
    let mut lines = text.lines().skip_while(|line| !line.starts_with(TABLE_HEADER)).skip(2);
    for line in lines.by_ref().take_while(|line| line.starts_with('|')) {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        let traps = cells.last().copied().unwrap_or_default().to_owned();
        for name in cells[0].split(',') {
            rows.push((name.trim().trim_matches('`').to_owned(), traps.clone()));
        }
    }
    rows
}

#[test]
fn every_opcode_is_a_row_of_the_spec_table() {
    let rows = spec_rows();
    assert!(rows.len() >= OPCODES.len(), "the spec's table was found: {} rows", rows.len());
    for row in OPCODES {
        assert!(rows.iter().any(|(name, _)| name == row.name), "`{}` is no row of {SPEC_PATH}", row.name);
    }
}

#[test]
fn traps_are_the_spec_rows_traps() {
    let rows = spec_rows();
    for row in OPCODES {
        let (_, traps) = rows.iter().find(|(name, _)| name == row.name).expect("the row exists");
        if traps.starts_with("none") {
            assert!(row.traps.is_empty(), "`{}` traps where the spec says none", row.name);
        }
        for trap in row.traps {
            assert!(
                traps.contains(&format!("`{}`", trap.name())),
                "`{}` traps {} unlike {traps}",
                row.name,
                trap.name()
            );
        }
    }
}

#[test]
fn week_four_rows_are_declared() {
    let names: Vec<&str> = Opcode::ALL.iter().map(|opcode| opcode.name()).collect();
    for name in [
        "const",
        "field",
        "load",
        "call",
        "call_c",
        "return",
        "add",
        "add_wrap",
        "add_overflow",
        "divide",
        "shift_left",
    ] {
        assert!(names.contains(&name), "{name}");
    }
    for name in ["bit_and", "bit_or", "bit_xor", "bit_not", "equal", "compare_greater_equal", "convert", "convert_wrap"]
    {
        assert!(names.contains(&name), "{name}");
    }
}

/// The trap names a traps cell writes in backticks.
fn backticked(cell: &str) -> Vec<String> {
    cell.split('`').skip(1).step_by(2).map(str::to_owned).collect()
}

#[test]
fn r347_opcode_file_declares_every_row_of_the_table() {
    let rows = spec_rows();
    let mut spec_names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    spec_names.sort_unstable();
    let mut declared: Vec<&str> = OPCODES.iter().map(|row| row.name).collect();
    declared.sort_unstable();
    assert_eq!(declared, spec_names, "opcode.rs declares exactly the opcodes of {SPEC_PATH}'s table");
    for row in OPCODES {
        let (_, traps) = rows.iter().find(|(name, _)| name == row.name).expect("the row exists");
        if traps.starts_with("its kind") {
            continue;
        }
        let mut expected = if traps.starts_with("none") { Vec::new() } else { backticked(traps) };
        expected.sort_unstable();
        let mut trapped: Vec<String> = row.traps.iter().map(|trap| trap.name().to_owned()).collect();
        trapped.sort_unstable();
        assert_eq!(trapped, expected, "`{}` traps what its row of {SPEC_PATH} names", row.name);
    }
}
