scope cross_push_step;

const meta := scope "std/meta";
const arena := scope "std/arena";

// A step from the end of one push into the next: the address is the next push's, the provenance the first's, R-327.
const step := fn(memory: *mut arena.Arena) -> Result(u32, arena.OutOfMemory) {
    let first := memory.push_slice(u32, 2)!;
    let second := memory.push_slice(u32, 2)!;
    second[0] = 9;
    let across := meta.element(first.start, 2);
    return *across;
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
