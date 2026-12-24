//! Structs of 24 bytes written through pointers and read by value, signed arithmetic.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Body := struct {
    position: s64;
    velocity: s64;
    mass: s64;
};

const energy := fn(body: Body) -> s64 {
    return body.mass * body.velocity * body.velocity + body.position;
};

const advance := fn(body: *mut Body, pull: s64) {
    body.velocity = body.velocity + pull;
    body.position = body.position + body.velocity;
};

const attract := fn(left: *mut Body, right: *mut Body) {
    if left.position < right.position {
        advance(left, right.mass);
        advance(right, 0 - left.mass);
    } else {
        advance(left, 0 - right.mass);
        advance(right, left.mass);
    }
};

const main := fn() {
    let mut first: Body = .{ position = 0 - s64.(rand() % 4), velocity = 0, mass = 3 };
    let mut second: Body = .{ position = s64.(rand() % 4), velocity = 1, mass = 2 };
    let mut peak: s64 = 0;
    let mut peaks: u64 = 0;
    let mut round: u32 = 0;
    while round < 200000 {
        attract(&mut first, &mut second);
        let total := energy(first) + energy(second);
        if total > peak {
            peak = total;
            peaks = peaks + 1;
        }
        round = round + 1;
    }
    print_number(peaks);
};
