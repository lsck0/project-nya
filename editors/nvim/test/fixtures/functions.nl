scope functions;

const main := fn() {
    let name := "x";
    apply(fn(x: i32) {
        return x;
    });
    let f := (fn() {
        x;
    });
};
