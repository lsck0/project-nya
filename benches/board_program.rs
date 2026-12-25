//! The program that the speed of the compiler is measured with, COMPILER_SPEC, Benchmarks and budgets: files of
//! functions that count the solutions of the queens on a board, each over a struct of its own. `benches/inputs.rs`,
//! `tests/scaling/axes.rs` and `tests/simulation/main.rs` hold it as a module.

/// The functions of one file.
pub const FILE_FUNCTIONS: u32 = 30;

/// A program of `file_count` files with `FILE_FUNCTIONS` functions each, by their path from the project root, `main.nl`
/// the last, which imports and calls every one: 84,100 lines for 100, and 205 of `main.nl`.
#[allow(dead_code, reason = "tests/scaling/axes.rs takes one file of it")]
pub fn program_files(file_count: u32) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut imports = String::new();
    let mut calls = String::new();
    for index in 0..file_count {
        let name = format!("unit_{index}");
        imports.push_str(&format!("const {name} := scope \"{name}\";\n"));
        calls.push_str(&format!(
            "    if {name}.solutions_count_0(.{{ full = 3, columns = 3, rising = 0, falling = 0 }}) != 1 {{ return; }}\n"
        ));
        files.push((format!("{name}.nl"), unit_text(&name, FILE_FUNCTIONS)));
    }
    files.push(("main.nl".to_owned(), format!("scope main;\n\n{imports}\nconst main := fn() {{\n{calls}}};\n")));
    files
}

/// A file of `count` pairs of a struct and a function with a loop, arithmetic and a call of itself, each 26 lines and two
/// empty ones.
pub fn unit_text(name: &str, count: u32) -> String {
    let mut text = format!("scope {name};\n\n");
    for index in 0..count {
        text.push_str(&format!(
            "pub const Board{index} := struct {{
    full: u32;
    columns: u32;
    rising: u32;
    falling: u32;
}};

pub const solutions_count_{index} := fn(board: Board{index}) -> u32 {{
    if board.columns == board.full {{
        return 1;
    }}
    let mut free := board.full & (board.full ^ (board.columns | (board.rising | board.falling)));
    let mut count: u32 = 0;
    while free != 0 {{
        let place := free ^ (free & (free - 1));
        free = free ^ place;
        let next: Board{index} = .{{
            full = board.full,
            columns = board.columns | place,
            rising = ((board.rising | place) * 2) & board.full,
            falling = (board.falling | place) / 2,
        }};
        count = count + solutions_count_{index}(next);
    }}
    return count;
}};


"
        ));
    }
    text.pop();
    text
}
