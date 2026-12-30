scope push_uninitialized_read;

const arena := scope "std/arena";

// A slot of a `push_uninitialized` read before it is written, R-328, R-277.
const step := fn(memory: *mut arena.Arena) -> Result(u32, arena.OutOfMemory) {
    let slots := memory.push_uninitialized(u32, 2)!;
    slots[1] = 5;
    return slots[0];
};

const stepped := fn(created: arena.Arena) -> u32 {
    let mut memory := created;
    defer memory.destroy();
    return switch step(&mut memory) {
        case .value(read): { read };
        case .error(_): { 0 };
    };
};

const probe := fn() -> u32 {
    return switch arena.Arena.create(.{ capacity_bytes = 65536 }) {
        case .value(created): { stepped(created) };
        case .error(_): { 0 };
    };
};
