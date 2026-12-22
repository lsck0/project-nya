scope ended_lifetime_block;

const FALLBACK: u32 = 0;

// A local's lifetime is its block; the pointer kept past it reads a target whose lifetime ended, R-327.
const probe := fn() -> u32 {
    let mut target: *u32 = &FALLBACK;
    if true {
        let inner: u32 = 7;
        target = &inner;
    }
    return *target;
};
