//! Five bodies under gravity in three dimensions, structs of floats in a slice.
scope main;

const convert := scope "std/convert";
const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut Planet;
@c_import(.{ library = "m" }) const sqrt: fn(value: f64) -> f64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Planet := struct {
    x: f64;
    y: f64;
    z: f64;
    velocity_x: f64;
    velocity_y: f64;
    velocity_z: f64;
    mass: f64;
};

const pull := fn(left: *mut Planet, right: *mut Planet) {
    let x := left.x - right.x;
    let y := left.y - right.y;
    let z := left.z - right.z;
    let square := x * x + y * y + z * z;
    let strength := 0.01 / (square * sqrt(square));
    left.velocity_x = left.velocity_x - x * right.mass * strength;
    left.velocity_y = left.velocity_y - y * right.mass * strength;
    left.velocity_z = left.velocity_z - z * right.mass * strength;
    right.velocity_x = right.velocity_x + x * left.mass * strength;
    right.velocity_y = right.velocity_y + y * left.mass * strength;
    right.velocity_z = right.velocity_z + z * left.mass * strength;
};

const advance := fn(planets: Slice(*mut Planet)) {
    let mut left: u64 = 0;
    while left < planets.count {
        let mut right := left + 1;
        while right < planets.count {
            pull(&mut planets[left], &mut planets[right]);
            right = right + 1;
        }
        left = left + 1;
    }
    let mut index: u64 = 0;
    while index < planets.count {
        let planet := &mut planets[index];
        planet.x = planet.x + 0.01 * planet.velocity_x;
        planet.y = planet.y + 0.01 * planet.velocity_y;
        planet.z = planet.z + 0.01 * planet.velocity_z;
        index = index + 1;
    }
};

const main := fn() {
    let planets := Slice(*mut Planet).{ start = calloc(5, 56), count = 5 };
    let mut index: u64 = 0;
    while index < planets.count {
        let planet := &mut planets[index];
        planet.x = f64.(rand() % 100) + 100.0;
        planet.y = f64.(rand() % 100) + 100.0;
        planet.z = f64.(rand() % 100) + 100.0 * convert.round_nearest(f64, index);
        planet.mass = f64.(rand() % 10) + 1.0;
        index = index + 1;
    }
    let mut round: u32 = 0;
    while round < 2000 {
        advance(planets);
        round = round + 1;
    }
    print_number(convert.truncate(u64, (planets[0].x + 1000.0) * 1000.0));
};
