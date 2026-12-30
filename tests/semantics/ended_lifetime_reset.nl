scope ended_lifetime_reset;

const arena := scope "std/arena";

// An arena reset ends the lifetime of every push in it, R-327.
const step := fn(memory: *mut arena.Arena) -> Result(u32, arena.OutOfMemory) {
    let kept := memory.push_slice(u32, 1)!;
    kept[0] = 3;
    let first := kept.start;
    memory.reset();
    return *first;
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
