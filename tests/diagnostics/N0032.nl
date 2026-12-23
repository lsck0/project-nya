scope N0032;

const Size := struct {
    width: u32;
    height: u32;
};

const area := fn(size: Size) -> u32 {
    let .{ width = w, height } := size;
    return w * height;
};
