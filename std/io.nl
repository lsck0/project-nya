//! Standard output, R-209.
scope io;

@c_import(.{ library = "c" })
const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

// temporary(print_line_function): until P5
// temporary(print_line_write_results): until P7
/// Writes `text` and a newline to standard output.
pub const print_line := fn(text: String) {
    write(1, text.start, text.count);
    write(1, "\n", 1);
};
