//! Randomness of the system that is none: every byte follows from the seed. A `release` build does not hold it, so no
//! program that ships makes its keys here: a simulation of optimized code is a `bench` build.
scope entropy;

const build := scope "std/build";
const code := scope "std/os/linux/code";
const entropies := scope "std/entropy";
const memory := scope "std/memory";
const meta := scope "std/meta";
const random := scope "std/random";
const worlds := scope "std/sim/world";

pub const Entropy := struct {
    world: *mut worlds.World;
    generator: random.Generator;
    drawn_bytes: u64 = 0;
};

pub const create := fn(world: *mut worlds.World) -> *mut Entropy {
    let entropy := worlds.kept(world.memory.push_uninitialized(Entropy, 1)).start;
    *entropy = .{ world, generator = world.jitter.child("entropy") };
    return entropy;
};

pub const table_of := fn(entropy: *mut Entropy) -> entropies.Table {
    // The one place that names `entropy_fill`, on the side a release build leaves out.
    if build.mode == .release {
        meta.trap(.assert, "a release build has no simulated entropy");
    } else {
        return .{ fill = entropy_fill, state = .some(meta.any(entropy)) };
    }
};

const entropy_fill := fn(table: *mut entropies.Table, bytes: Slice(*mut u8)) -> Result(void, entropies.Error) {
    let entropy := worlds.state_of(Entropy, table.state);
    if entropy.world.cross(.entropy_fill, "entropy") == .some(.entropy_fails) {
        memory.fill(bytes, 0);
        return .error(.failed(.{ code = code.INPUT_OUTPUT }));
    }
    entropy.generator.fill(bytes);
    entropy.drawn_bytes += bytes.count;
};
