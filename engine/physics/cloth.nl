//! Cloth: a grid of particles held together by links, pinned where it hangs, blown by wind and kept out of capsules. A
//! grid of one column is a rope. It knows no solver and pushes nothing back, so it runs beside a world or without one.
//!
//! ```nya
//! let hang: cloth.Options = .{ across = .{ 0.1, 0, 0 }, down = .{ 0, -0.1, 0 }, columns = 16, rows = 24 };
//! let banner := cloth.Cloth.create(memory, hang)!;
//! banner.step_in(tick.seconds, 2.0, fn[breeze](point) breeze.at(point));
//! ```
//!
//! Extended position based dynamics, Macklin and Müller 2016, in small substeps: the same run on every machine.
scope cloth;

const arena := scope "std/arena";
const convert := scope "std/convert";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";

pub const PARTICLES_MAX: u64 = 1024;
pub const CAPSULES_MAX: u64 = 16;
pub const SUBSTEPS_MAX: u32 = 64;

const EPSILON: f32 = 1e-6;
const UP: f32x3 = .{ 0, 1, 0 };

pub const Options := struct {
    name: String = "cloth";
    /// Where the first particle hangs.
    origin: f32x3 = .{};
    /// From one particle to the next in a row, and from one row to the next.
    across: f32x3;
    down: f32x3;
    columns: u32;
    rows: u32;
    /// Of one particle, in kilograms.
    particle_mass: f32 = 0.02;
    gravity: f32x3 = .{ 0, -9.81, 0 };
    /// More is stiffer, and costs as much more.
    substeps: u32 = 8;
    /// Per second, how fast the speed dies away.
    damping: f32 = 0.5;
    /// How far the cloth stays from a capsule.
    thickness: f32 = 0.02;
    /// How much a link gives, 0 not at all. In metres per newton.
    stretch_compliance: f32 = 0.0;
    bend_compliance: f32 = 0.001;
    is_top_pinned: b8 = true;
};

pub const CreateError := union {
    /// No column or no row, or more than `PARTICLES_MAX` particles.
    grid_out_of_bounds: struct { columns: u32; rows: u32; };
    /// Not finite, below 0, or so large that the solver's squares are not finite.
    option_out_of_bounds: String;
    out_of_memory;
};

pub const Capsule := struct {
    from: f32x3;
    to: f32x3;
    /// Where the last step left the two ends, which the next one sweeps from.
    from_before: f32x3;
    to_before: f32x3;
    radius: f32;
};

pub const Cloth := struct {
    options: Options;
    /// By row, `columns` to each. For a renderer, with `positions_before` to blend from.
    positions: Slice(*mut f32x3);
    positions_before: Slice(*mut f32x3);
    velocities: Slice(*mut f32x3);
    pin_targets: Slice(*mut f32x3);
    is_pinned: Slice(*mut b8);
    capsules: (?Capsule)[CAPSULES_MAX];
    rest_lengths: f32[LINKS.count];
    /// Within a step: the substep's start, and the air and the faces at the step's.
    starts: Slice(*mut f32x3);
    airs: Slice(*mut f32x3);
    normals: Slice(*mut f32x3);
    listed: live.Object;
    /// Whether a number that is not finite was refused, which is said once.
    has_refused: b8;
};

/// Links of one kind: from the particle `first_column` on in a row to the one `second_column` on, `second_row` rows
/// further.
const Link := struct {
    first_column: u32;
    second_column: u32;
    second_row: u32;
    is_bend: b8 = false;
};

const LINKS: Link[6] = .{
    .{ first_column = 0, second_column = 1, second_row = 0 },
    .{ first_column = 0, second_column = 0, second_row = 1 },
    .{ first_column = 0, second_column = 1, second_row = 1 },
    .{ first_column = 1, second_column = 0, second_row = 1 },
    .{ first_column = 0, second_column = 2, second_row = 0, is_bend = true },
    .{ first_column = 0, second_column = 0, second_row = 2, is_bend = true },
};

const CLOTH: live.Kind = .{
    name = "cloth",
    numbers = .{
        .{ name = "particles", unit = .count },
        .{ name = "capsules", unit = .count, bound = .refuses },
        .{ name = "places and winds refused" },
    },
};
const PARTICLES: u64 = 0;
const CAPSULES: u64 = 1;
const REFUSED: u64 = 2;

/// Stands in `memory`, which holds it until the memory goes.
pub const Cloth.create := fn(
    memory: *mut arena.Arena,
    options: Options,
    site: meta.Location = meta.caller(),
) -> Result(*mut Cloth, CreateError) {
    if let .error(reason) := options.check() {
        log.warn("a cloth was refused", .{ name = options.name, reason, site });
        return .error(reason);
    }
    let count := u64.(options.columns) * options.rows;
    let cloth := memory.push(Cloth)!;
    cloth.options = options;
    cloth.positions = memory.push_slice(f32x3, count)!;
    cloth.positions_before = memory.push_slice(f32x3, count)!;
    cloth.velocities = memory.push_slice(f32x3, count)!;
    cloth.pin_targets = memory.push_slice(f32x3, count)!;
    cloth.is_pinned = memory.push_slice(b8, count)!;
    cloth.starts = memory.push_slice(f32x3, count)!;
    cloth.airs = memory.push_slice(f32x3, count)!;
    cloth.normals = memory.push_slice(f32x3, count)!;
    for row in 0 .. options.rows {
        for column in 0 .. options.columns {
            let place := options.origin
                + options.across * convert.exact(f32, column)
                + options.down * convert.exact(f32, row);
            let index := cloth.index(column, row);
            cloth.positions[index] = place;
            cloth.positions_before[index] = place;
            cloth.pin_targets[index] = place;
            cloth.is_pinned[index] = options.is_top_pinned and row == 0;
        }
    }
    for family in 0 .. LINKS.count {
        let link := &LINKS[family];
        let along := convert.exact(f32, link.second_column) - convert.exact(f32, link.first_column);
        cloth.rest_lengths[family] = math.length(
            options.across * along + options.down * convert.exact(f32, link.second_row),
        );
    }
    cloth.listed = context.live.open(&CLOTH, options.name, site);
    context.live.set(cloth.listed, PARTICLES, count);
    context.live.capacity_set(cloth.listed, CAPSULES, CAPSULES_MAX);
    return cloth;
};

/// Takes it off `context.live`; the particles go with their arena.
#resource.Release
pub const Cloth.destroy := fn(cloth: *mut Cloth, site: meta.Location = meta.caller()) {
    context.live.close(cloth.listed, site);
};

const Options.check := fn(options: *Options) -> Result(void, CreateError) {
    let count := u64.(options.columns) * options.rows;
    if count == 0 or count > PARTICLES_MAX {
        return .error(.grid_out_of_bounds(.{ columns = options.columns, rows = options.rows }));
    }
    let size := math.length(options.across) * convert.exact(f32, options.columns)
        + math.length(options.down) * convert.exact(f32, options.rows);
    if not math.is_finite(options.origin) or not math.is_finite(size * size) {
        return .error(.option_out_of_bounds("origin, across, down"));
    }
    if not math.is_finite(options.gravity) {
        return .error(.option_out_of_bounds("gravity"));
    }
    if not (options.particle_mass > 0.0 and math.is_finite(options.particle_mass))
        or not math.is_finite(1.0 / options.particle_mass)
        {
            return .error(.option_out_of_bounds("particle_mass"));
        }
    if options.substeps == 0 or options.substeps > SUBSTEPS_MAX {
        return .error(.option_out_of_bounds("substeps"));
    }
    if not is_amount(options.damping) {
        return .error(.option_out_of_bounds("damping"));
    }
    if not is_amount(options.thickness) {
        return .error(.option_out_of_bounds("thickness"));
    }
    if not is_amount(options.stretch_compliance) or not is_amount(options.bend_compliance) {
        return .error(.option_out_of_bounds("stretch_compliance, bend_compliance"));
    }
};

const is_amount := fn(value: f32) -> b8 {
    return math.is_finite(value) and value >= 0.0;
};

/// The particle at a place of the grid.
pub const Cloth.index := fn(cloth: *Cloth, column: u32, row: u32) -> u32
requires column < cloth.options.columns and row < cloth.options.rows
{
    return row * cloth.options.columns + column;
};

// PINS

/// Counts a place or a wind that is not finite, and says so once. What the place was for stays where it is, and the air
/// stands still there.
const Cloth.refuse := fn(cloth: *mut Cloth) {
    context.live.add(cloth.listed, REFUSED);
    if not cloth.has_refused {
        cloth.has_refused = true;
        context.live.failed(cloth.listed, "a place or a wind was not finite");
        log.warn("a cloth was given a place or a wind that is not finite", .{ name = cloth.options.name });
    }
};

/// Holds a particle at `target`, where the next step brings it.
pub const Cloth.pin := fn(cloth: *mut Cloth, particle: u32, target: f32x3)
requires u64.(particle) < cloth.positions.count
{
    if not math.is_finite(target) {
        cloth.refuse();
        return;
    }
    cloth.is_pinned[particle] = true;
    cloth.pin_targets[particle] = target;
};

/// It flies on with the speed the last step swept it at.
pub const Cloth.unpin := fn(cloth: *mut Cloth, particle: u32)
requires u64.(particle) < cloth.positions.count
{
    cloth.is_pinned[particle] = false;
};

// CAPSULES

/// Both ends the same is a ball. Nothing is swept into place by the step after it was added.
pub const Cloth.capsule_add := fn(
    cloth: *mut Cloth,
    from: f32x3,
    to: f32x3,
    radius: f32,
) -> Result(u32, union { full; })
requires math.is_finite(from) and math.is_finite(to) and is_amount(radius)
{
    for index in 0 .. CAPSULES_MAX {
        if cloth.capsules[index] is .none {
            cloth.capsules[index] = .some(.{ from, to, from_before = from, to_before = to, radius });
            context.live.add(cloth.listed, CAPSULES, 1);
            return convert.exact(u32, index);
        }
    }
    context.live.failed(cloth.listed, "no capsule is free");
    log.warn("a cloth has no capsule left", .{ name = cloth.options.name, holds = CAPSULES_MAX });
    return .error(.full);
};

pub const Cloth.capsule_remove := fn(cloth: *mut Cloth, capsule: u32)
requires cloth.capsules[capsule] is .some(_)
{
    cloth.capsules[capsule] = .none;
    context.live.subtract(cloth.listed, CAPSULES, 1);
};

/// Where it shall be at the end of the next step, which sweeps it there.
pub const Cloth.capsule_move := fn(cloth: *mut Cloth, capsule: u32, from: f32x3, to: f32x3) {
    if not math.is_finite(from) or not math.is_finite(to) {
        cloth.refuse();
        return;
    }
    let .some(moved) := &mut cloth.capsules[capsule] else {
        meta.trap(.assert, "a capsule that is not in use was moved");
    };
    moved.from = from;
    moved.to = to;
};

pub const Cloth.capsules_free := fn(cloth: *Cloth) -> u64 {
    let mut free: u64 = 0;
    for capsule in cloth.capsules {
        if *capsule is .none {
            free += 1;
        }
    }
    return free;
};

// THE STEP

/// In still air that does not hold it.
pub const Cloth.step := fn(cloth: *mut Cloth, seconds: f32) {
    cloth.step_in(seconds, 0.0, fn(_) f32x3.{});
};

/// In a wind: `wind_at` gives the air's velocity at a point, and `influence` how fast per second the cloth takes it on.
/// A sheet takes it on its face alone, which fills and ripples it; a rope has none and is dragged whole.
pub const Cloth.step_in := fn(cloth: *mut Cloth, seconds: f32, influence: f32, $wind_at: fn(point: f32x3) -> f32x3)
requires math.is_finite(seconds) and is_amount(influence)
{
    let options := &cloth.options;
    let count := cloth.positions.count;
    let substeps_count := convert.exact(f32, options.substeps);
    let part := seconds / substeps_count;
    for index in 0 .. count {
        cloth.positions_before[index] = cloth.positions[index];
    }
    if part < EPSILON {
        return;
    }
    let keep := math.exp(-options.damping * part);
    let drag := math.min(influence * part, 1.0);
    let is_blown := influence > 0.0;
    let is_sheet := options.columns > 1 and options.rows > 1;

    // Air and faces move far slower than a substep, so both are read once.
    if is_blown {
        for index in 0 .. count {
            let air := wind_at(cloth.positions[index]);
            let is_wind := math.is_finite(air);
            cloth.airs[index] = if is_wind { air } else { .{} };
            if not is_wind {
                cloth.refuse();
            }
        }
        if is_sheet {
            cloth.normals_read();
        }
    }
    for substep in 0 .. options.substeps {
        let sweep := convert.exact(f32, substep + 1) / substeps_count;
        for index in 0 .. count {
            cloth.starts[index] = cloth.positions[index];
            if cloth.is_pinned[index] {
                cloth.positions[index] = swept(cloth.positions_before[index], cloth.pin_targets[index], sweep);
                continue;
            }
            if is_blown {
                let slip := cloth.airs[index] - cloth.velocities[index];
                let normal := cloth.normals[index];
                cloth.velocities[index] += (if is_sheet { normal * math.dot(normal, slip) } else { slip }) * drag;
            }
            cloth.velocities[index] += options.gravity * part;
            cloth.positions[index] += cloth.velocities[index] * part;
        }
        cloth.links_solve(1.0 / (part * part));
        cloth.capsules_solve(sweep);
        // From what the links left, so a held particle carries no speed that it was denied.
        for index in 0 .. count {
            let velocity := (cloth.positions[index] - cloth.starts[index]) / part;
            cloth.velocities[index] = if cloth.is_pinned[index] { velocity } else { velocity * keep };
        }
    }
    for index in 0 .. CAPSULES_MAX {
        if let .some(capsule) := &mut cloth.capsules[index] {
            capsule.from_before = capsule.from;
            capsule.to_before = capsule.to;
        }
    }
};

/// The whole way is `to` itself, and not a sum that rounds beside it.
const swept := fn(from: f32x3, to: f32x3, sweep: f32) -> f32x3 {
    return if sweep >= 1.0 { to } else { from + (to - from) * sweep };
};

/// Across a particle's neighbours in its row and in its column. Zero where they fold onto a line.
const Cloth.normals_read := fn(cloth: *mut Cloth) {
    let columns := cloth.options.columns;
    let rows := cloth.options.rows;
    for row in 0 .. rows {
        for column in 0 .. columns {
            let index := cloth.index(column, row);
            let right := if column + 1 < columns { index + 1 } else { index };
            let left := if column > 0 { index - 1 } else { index };
            let under := if row + 1 < rows { index + columns } else { index };
            let over := if row > 0 { index - columns } else { index };
            let face := math.cross(
                cloth.positions[right] - cloth.positions[left],
                cloth.positions[under] - cloth.positions[over],
            );
            // No fixed bound: the face of a small square is tiny and still a face.
            let area := math.length(face);
            cloth.normals[index] = if area > 0.0 { face / area } else { f32x3.{} };
        }
    }
};

const Cloth.links_solve := fn(cloth: *mut Cloth, inverse_square: f32) {
    let options := &cloth.options;
    let weight := 1.0 / options.particle_mass;
    for family in 0 .. LINKS.count {
        let link := &LINKS[family];
        let reach := math.max(link.first_column, link.second_column);
        if options.columns <= reach or options.rows <= link.second_row {
            continue;
        }
        let rest := cloth.rest_lengths[family];
        let compliance := if link.is_bend { options.bend_compliance } else { options.stretch_compliance };
        let give := compliance * inverse_square;
        for row in 0 .. options.rows - link.second_row {
            for column in 0 .. options.columns - reach {
                let first := cloth.index(column + link.first_column, row);
                let second := cloth.index(column + link.second_column, row + link.second_row);
                let first_weight := if cloth.is_pinned[first] { 0.0 } else { weight };
                let second_weight := if cloth.is_pinned[second] { 0.0 } else { weight };
                let share := first_weight + second_weight + give;
                let apart := cloth.positions[second] - cloth.positions[first];
                let length := math.length(apart);
                if share <= 0.0 or length < EPSILON {
                    continue;
                }
                let correction := apart * ((length - rest) / (share * length));
                cloth.positions[first] += correction * first_weight;
                cloth.positions[second] -= correction * second_weight;
            }
        }
    }
};

const Core := struct {
    from: f32x3;
    way: f32x3;
    /// 0 for a ball, which has no way to look along.
    inverse_square: f32;
    reach: f32;
};

/// Pushes the free particles out of every capsule, each `sweep` of the way from where the last step left it.
const Cloth.capsules_solve := fn(cloth: *mut Cloth, sweep: f32) {
    let mut cores: list.Fixed(Core, CAPSULES_MAX) = .{};
    for held in cloth.capsules {
        if let .some(capsule) := *held {
            let from := swept(capsule.from_before, capsule.from, sweep);
            let way := swept(capsule.to_before, capsule.to, sweep) - from;
            let square := math.dot(way, way);
            _ = cores.push(
                .{
                    from,
                    way,
                    inverse_square = if square < EPSILON { 0.0 } else { 1.0 / square },
                    reach = capsule.radius + cloth.options.thickness,
                },
            );
        }
    }
    if cores.view().count == 0 {
        return;
    }
    for index in 0 .. cloth.positions.count {
        if cloth.is_pinned[index] {
            continue;
        }
        let mut place := cloth.positions[index];
        for core in cores.view() {
            let along := math.clamp(math.dot(place - core.from, core.way) * core.inverse_square, 0.0 ..= 1.0);
            let nearest := core.from + core.way * along;
            let away := place - nearest;
            let square := math.dot(away, away);
            if square < core.reach * core.reach {
                // On the core itself no way out is better than another, and up is the same in every run.
                let distance := math.sqrt(square);
                place = nearest + (if distance < EPSILON { UP } else { away / distance }) * core.reach;
            }
        }
        cloth.positions[index] = place;
    }
};
