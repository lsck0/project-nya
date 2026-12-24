scope N0048;

const pointer_to := fn(count: u32) -> *u32 {
    return &count;
};

const held := pointer_to(3);
