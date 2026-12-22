scope c_bool_two;

@c_import(.{ library = "c" })
const memset: fn(target: *mut b8, value: s32, count: u64) -> *mut b8;

// A `b8` C wrote as 2, read as its type, R-329.
const probe := fn() -> u32 {
    let mut ready: b8 = false;
    let filled := memset(&mut ready, 2, 1);
    if *filled {
        return 1;
    }
    return 0;
};
