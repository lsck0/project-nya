scope invalid_enum_from_c;

const Mode := enum u8 {
    idle;
    running;
};

@c_import(.{ library = "c" })
const memset: fn(target: *mut Mode, value: s32, count: u64) -> *mut Mode;

// A closed enum C wrote as 7, none of its values, read as its type, R-329.
const probe := fn() -> u32 {
    let mut mode: Mode = .idle;
    let filled := memset(&mut mode, 7, 1);
    return switch *filled {
        case .idle: { 1 };
        case .running: { 2 };
    };
};
