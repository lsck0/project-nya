scope N0020;

const Point := struct {
    x: u32;
};

const height := fn(point: Point) -> u32 {
    return point.y;
};
