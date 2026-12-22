//! The line a test program holds a needle on, shared by `tests/frontend/` and `tests/backend/` through `#[path]`.

/// The 1-based line of the first line of `source` holding `needle`.
pub fn line_of(source: &[u8], needle: &str) -> u64 {
    let text = std::str::from_utf8(source).expect("a test program is UTF-8");
    let index = text.lines().position(|line| line.contains(needle)).expect("the needle stands in the program");
    u64::try_from(index + 1).expect("a line number fits")
}
