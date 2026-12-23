scope N0012;

const first := fn(left: u32, right: u32) -> u32 {
    return left;
};

const both := fn(count: u32) -> u32 {
    return first(count);
};
