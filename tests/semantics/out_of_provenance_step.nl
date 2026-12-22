scope out_of_provenance_step;

const meta := scope "std/meta";

// One past the end of a local array: the step keeps the local's provenance, the read leaves it, R-327.
const probe := fn() -> u32 {
    let items: u32[4] = .{ 1, 2, 3, 4 };
    let past := meta.element(&items[0], 4);
    return *past;
};
