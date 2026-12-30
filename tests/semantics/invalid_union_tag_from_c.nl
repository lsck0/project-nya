scope invalid_union_tag_from_c;

const meta := scope "std/meta";

const Shape := union {
    circle: u32;
    square: u32;
};

@c_import(.{ library = "c" })
const memset: fn(target: *mut Shape, value: s32, count: u64) -> *mut Shape;

// A union whose bytes C filled with 0xff, its tag none of its variants, read as its type, R-329.
const probe := fn() -> u32 {
    let mut shape: Shape = .circle(1);
    let filled := memset(&mut shape, 255, meta.size_of(Shape));
    return switch *filled {
        case .circle(radius): { radius };
        case .square(side): { side };
    };
};
