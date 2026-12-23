//! Standard output, R-209.
scope io;

@c_import(.{ library = "c" })
const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

// temporary(println_function): until P5
// temporary(println_write_results): until P7
/// Writes `text` and a newline to standard output.
pub const println := fn(text: String) {
    write(1, text.start, text.count);
    write(1, "\n", 1);
};

// temporary(println_function): until P5
// temporary(println_write_results): until P7
/// Writes `text` to standard output, with no newline.
pub const print := fn(text: String) {
    write(1, text.start, text.count);
};
