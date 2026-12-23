scope N0015;

const Point := struct {
    x: u32;
};

const sum := fn(left: Point, right: Point) -> Point {
    return left <+> right;
};
