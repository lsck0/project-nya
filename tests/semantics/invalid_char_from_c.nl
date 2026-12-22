scope invalid_char_from_c;

const SURROGATE: u32 = 0xd800;

@c_import(.{ library = "c" })
const memcpy: fn(target: *mut char, source: *u32, count: u64) -> *mut char;

// A `char` C wrote as U+D800, a surrogate and no Unicode scalar value, read as its type, R-329.
const probe := fn() -> u32 {
    let mut letter: char = 'a';
    let copied := memcpy(&mut letter, &SURROGATE, 4);
    let read := *copied;
    return read.value();
};
