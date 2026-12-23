//! The sky behind a scene, drawn from colours and directions alone: a gradient, the ground below it, a sun, a moon,
//! stars, shooting stars, clouds and the thin high ones over them.
scope sky;

const .{ gpu, math, random } := scope "std";
const .{ View } := scope "engine/render3d/camera";
const .{ TargetPoint, cloud_density, floor_lanes, hash, noise } := scope "engine/render3d/shader";
const .{ saturate, smoothstep } := scope "engine/gpu";

/// How many shooting stars there are at once.
pub const METEORS: u32 = 3;
/// Seconds one is seen.
const METEOR_LIFE: f32 = 1.3;
/// Seconds after which the sky's clock starts again. An `f32` loses the milliseconds a streak moves by within a day.
const CLOCK_WRAP: f32 = 3600.0;

/// A sun or a moon.
pub const Disc := struct {
    /// Toward it from the eye, of any length but 0.
    direction: f32x3;
    color: f32x3 = .{ 1.0, 0.96, 0.84 };
    /// Its brightness and its halo's. 0 draws neither.
    intensity: f32 = 1.0;
    /// How tightly the halo hugs it.
    halo: f32 = 64.0;
    // A NaN passes: `Scene.create` leaves out the sky it is in.
} requires not (math.length(direction) <= 0.0) and intensity >= 0.0 and halo > 0.0;

/// The plane of the low clouds. `shading.CloudShadow` with the same numbers shades the ground under them.
pub const Clouds := struct {
    /// How much of the sky they cover, 0, which draws none, to 1.
    coverage: f32 = 0.5;
    /// The lit side, away from the sun, and the dark one.
    color: f32x3 = .{ 1, 1, 1 };
    shade: f32x3 = .{ 0.72, 0.78, 0.86 };
    /// Noise cells per unit of the plane; more is smaller clouds.
    scale: f32 = 1.0;
    /// How soft an edge is. Little is cut paper.
    softness: f32 = 0.1;
    /// How far the plane has drifted, in its own units. A program moves it with the wind.
    offset: f32x2 = .{ 0, 0 };
    /// Which way the wind carries them, on x and z. The high ones lie along it.
    wind: f32x2 = .{ 1, 0 };
    /// How bright thin edges glow toward the sun.
    rim: f32 = 0.0;
    /// How far those near the horizon take its colour, 0 to 1.
    haze: f32 = 0.0;
    /// World units over the origin.
    height: f32 = 300.0;
    /// The high thin ones: how much they cover, their size, and how many times longer than wide they are.
    streak_coverage: f32 = 0.0;
    streak_scale: f32 = 0.5;
    streak_stretch: f32 = 4.0;
} requires softness > 0.0 and height > 0.0 and not (math.length(wind) <= 0.0) and streak_stretch >= 1.0;

pub const Sky := struct {
    /// Straight up, at eye level, and below it.
    zenith: f32x3 = .{ 0.28, 0.51, 0.85 };
    horizon: f32x3 = .{ 0.72, 0.84, 0.96 };
    ground: f32x3 = .{ 0.16, 0.18, 0.24 };
    /// The exponent of the way from horizon to zenith; 1 is straight.
    gradient: f32 = 1.0;
    /// How wide the band between sky and ground is.
    ground_blend: f32 = 0.08;
    sun: Disc = .{ direction = .{ 0, 1, 0 }, intensity = 0.0 };
    moon: Disc = .{ direction = .{ 0, -1, 0 }, color = .{ 0.92, 0.94, 1.0 }, intensity = 0.0 };
    /// Half of either disc's width in radians. The real one's is 0.0047, about half of this. Below 0.001 a disc's rim
    /// would be narrower than the numbers a shader has.
    disc_angle: f32 = 0.0087;
    /// How plainly the stars show, 0 to 1.
    stars: f32 = 0.0;
    /// Shooting stars a minute, while there are stars.
    meteors: f32 = 0.0;
    /// The clock stars twinkle by and streaks fall by, in seconds.
    seconds: f32 = 0.0;
    clouds: ?Clouds = .none;
} requires gradient > 0.0 and ground_blend > 0.0 and disc_angle >= 0.001 and not (seconds < 0.0);

/// Whether its discs, its clouds and its clock have numbers to stand by.
pub const Sky.is_placed := fn(sky: *Sky) -> b8 {
    let is_blown := if let .some(clouds) := &sky.clouds { math.is_finite(clouds.wind) } else { true };
    return is_blown
        and math.is_finite(sky.sun.direction)
        and math.is_finite(sky.moon.direction)
        and math.is_finite(sky.seconds)
        and math.is_finite(sky.meteors);
};

/// The colour of still water that sees the sky and nothing else.
pub const Sky.mirror := fn(sky: *Sky) -> f32x3 {
    return math.lerp(sky.horizon, sky.zenith, 0.35);
};

/// One streak. It stays where it was born in the sky when the camera turns.
pub const Meteor := struct {
    from: f32x3 = .{ 0, 1, 0 };
    heading: f32x3 = .{ 1, 0, 0 };
    born: f32 = 0.0;
    is_alive: b8 = false;
};

/// The shooting stars, kept from frame to frame. They are seen and nothing else, so they roll their own dice from a seed
/// and no simulation depends on them.
pub const Meteors := struct {
    slots: Meteor[METEORS] = .{ .{}, .{}, .{} };
    clock: f32 = 0.0;
    dice: random.Generator;
};

pub const Meteors.create := fn(seed: u64 = 0) -> Meteors {
    return .{ dice = random.create(.{ seed, name = "meteors" }) };
};

const Meteors.step := fn(meteors: *mut Meteors, sky: *Sky, view: *View, clock: f32) {
    let passed := clock - meteors.clock;
    meteors.clock = clock;
    // A clock that started again, jumped or stood still rolls nothing.
    let rolls := passed > 0.0 and passed < 0.5 and sky.stars > 0.0;
    let chance := sky.meteors / 60.0 * passed / 3.0;
    for meteor in &mut meteors.slots {
        let age := clock - meteor.born;
        if meteor.is_alive and (age < 0.0 or age > METEOR_LIFE) {
            meteor.is_alive = false;
        }
        if not meteor.is_alive and rolls and meteors.dice.unit(f32) < chance {
            *meteor = born(&mut meteors.dice, view, clock);
        }
    }
};

/// In the upper part of what the camera sees, falling across it.
const born := fn(dice: *mut random.Generator, view: *View, clock: f32) -> Meteor {
    let axes := &view.basis;
    let tangent := view.camera.tangent();
    let across := (dice.unit(f32) * 2.0 - 1.0) * 0.8 * tangent * view.aspect;
    let above := (0.25 + 0.65 * dice.unit(f32)) * tangent;
    let mut from := math.normalize(axes.forward + axes.right * across + axes.up * above);
    if from.y < 0.2 {
        // Over the band where the horizon fades it out.
        from = math.normalize(f32x3.{ from.x, 0.2, from.z });
    }
    let side: f32 = if dice.unit(f32) < 0.5 { -1.0 } else { 1.0 };
    let fall: f32x3 = .{ 0, -0.35 - 0.3 * dice.unit(f32), 0 };
    return .{ from, heading = math.normalize(axes.right * side + fall), born = clock, is_alive = true };
};

@gpu.layout(.std140)
pub const Uniform := struct {
    right: f32x3;
    tangent: f32;
    up: f32x3;
    aspect: f32;
    forward: f32x3;
    gradient: f32;
    sun_direction: f32x3;
    disc_cosine: f32;
    zenith: f32x3;
    sun_halo: f32;
    horizon: f32x3;
    ground_blend: f32;
    sun_color: f32x3;
    sun_intensity: f32;
    ground: f32x3;
    stars: f32;
    cloud_color: f32x3;
    cloud_coverage: f32;
    cloud_shade: f32x3;
    cloud_scale: f32;
    cloud_offset: f32x2;
    cloud_softness: f32;
    cloud_rim: f32;
    wind: f32x2;
    streak_coverage: f32;
    streak_scale: f32;
    streak_stretch: f32;
    cloud_haze: f32;
    clock: f32;
    /// 1 when a streak may be seen, or the loop over them is skipped.
    has_meteors: f32;
    /// How much of its life a streak has lived in the last lane, below 0 for none.
    meteor_from: f32x4[METEORS];
    meteor_heading: f32x4[METEORS];
    moon_direction: f32x3;
    moon_halo: f32;
    moon_color: f32x3;
    moon_intensity: f32;
};

pub const Uniform.create := fn(sky: *Sky, view: *View, meteors: *mut Meteors) -> Uniform {
    let clock := math.fmod(sky.seconds, CLOCK_WRAP);
    meteors.step(sky, view, clock);
    let clouds := sky.clouds.or(.{ coverage = 0.0 });
    let eye := view.camera.position.xz;
    let mut uniform: Uniform = .{
        right = view.basis.right,
        tangent = view.camera.tangent(),
        up = view.basis.up,
        aspect = view.aspect,
        forward = view.basis.forward,
        gradient = sky.gradient,
        sun_direction = math.normalize(sky.sun.direction),
        disc_cosine = math.cos(sky.disc_angle),
        zenith = sky.zenith,
        sun_halo = sky.sun.halo,
        horizon = sky.horizon,
        ground_blend = sky.ground_blend,
        sun_color = sky.sun.color,
        sun_intensity = sky.sun.intensity,
        ground = sky.ground,
        stars = saturate(sky.stars),
        cloud_color = clouds.color,
        cloud_coverage = saturate(clouds.coverage),
        cloud_shade = clouds.shade,
        cloud_scale = clouds.scale,
        // The plane stands still in the world, so a shadow stays under its cloud as the eye moves.
        cloud_offset = clouds.offset + eye * (clouds.scale / clouds.height),
        cloud_softness = clouds.softness,
        cloud_rim = clouds.rim,
        wind = math.normalize(clouds.wind),
        streak_coverage = saturate(clouds.streak_coverage),
        streak_scale = clouds.streak_scale,
        streak_stretch = clouds.streak_stretch,
        cloud_haze = saturate(clouds.haze),
        clock,
        has_meteors = if sky.meteors > 0.0 { 1.0 } else { 0.0 },
        meteor_from = .{ .{ 0, 1, 0, -1 }, .{ 0, 1, 0, -1 }, .{ 0, 1, 0, -1 } },
        meteor_heading = .{ .{ 1, 0, 0, 0 }, .{ 1, 0, 0, 0 }, .{ 1, 0, 0, 0 } },
        moon_direction = math.normalize(sky.moon.direction),
        moon_halo = sky.moon.halo,
        moon_color = sky.moon.color,
        moon_intensity = sky.moon.intensity,
    };
    for slot in 0 .. METEORS {
        let meteor := &meteors.slots[slot];
        if meteor.is_alive {
            uniform.meteor_from[slot] = .{ meteor.from, (clock - meteor.born) / METEOR_LIFE };
            uniform.meteor_heading[slot] = .{ meteor.heading, 0 };
        }
    }
    return uniform;
};

/// The sky as a mirror lying level sees it: up is down, across stays.
pub const Uniform.mirrored := fn(uniform: *Uniform) -> Uniform {
    const DOWN: f32x3 = .{ 1, -1, 1 };
    let mut seen := *uniform;
    seen.right = uniform.right * DOWN;
    seen.up = uniform.up * DOWN;
    seen.forward = uniform.forward * DOWN;
    return seen;
};

const meteor_light := fn(sky: *Uniform, ray: f32x3) -> f32 {
    let mut light: f32 = 0.0;
    for slot in 0 .. METEORS {
        let life := sky.meteor_from[slot].w;
        if life < 0.0 or life > 1.0 {
            continue;
        }
        let from := sky.meteor_from[slot].xyz;
        let travel := sky.meteor_heading[slot].xyz * 0.5;
        let head := math.normalize(from + travel * life);
        let trail := math.normalize(from + travel * math.max(life - 0.6, 0.0));
        let along := head - trail;
        let share := saturate(math.dot(ray - trail, along) / math.max(math.dot(along, along), 1e-6));
        let distance := math.distance(ray, trail + along * share);
        let core := 1.0 - smoothstep(0.0012, 0.005, distance);
        let glow := (1.0 - smoothstep(0.0, 0.02, distance)) * 0.4;
        let spot := (1.0 - smoothstep(0.0, 0.008, math.distance(ray, head))) * 2.5;
        let fade := smoothstep(0.0, 0.12, life) * (1.0 - smoothstep(0.8, 1.0, life));
        light += ((core + glow) * share * share * 2.6 + spot) * fade;
    }
    return light;
};

/// Stars in cells of the upper half unfolded onto a square, which crowds them nowhere. One smaller than a pixel is drawn
/// a pixel wide and that much dimmer, so it does not flicker as the camera turns.
const star_light := fn(sky: *Uniform, ray: f32x3, pixel: f32) -> f32 {
    const CELLS: f32 = 72.0;
    let unfolded := ray.xz / (math.abs(ray.x) + math.abs(ray.y) + math.abs(ray.z));
    let cell := floor_lanes(unfolded * CELLS);
    if hash(cell) <= 0.93 {
        return 0.0;
    }
    let middle := (cell + 0.25 + f32x2.{ hash(cell + 7.3), hash(cell + 19.1) } * 0.5) / CELLS;
    let star := math.normalize(f32x3.{ middle.x, 1.0 - math.abs(middle.x) - math.abs(middle.y), middle.y });
    let size := 0.0012 + 0.0016 * hash(cell + 3.7);
    let radius := math.max(size, pixel);
    let light := 1.0 - smoothstep(radius * 0.5, radius, math.distance(ray, star));
    let twinkle := 0.8 + 0.2 * math.sin(math.tau * (sky.clock * 0.4 + hash(cell + 11.9)));
    return light * twinkle * (size * size) / (radius * radius);
};

const disc_light := fn(sky: *Uniform, ray: f32x3, toward: f32x3, halo: f32) -> f32 {
    let alignment := math.dot(ray, toward);
    let disc := smoothstep(sky.disc_cosine, sky.disc_cosine + (1.0 - sky.disc_cosine) * 0.15, alignment);
    return disc + math.pow(saturate(alignment), halo) * 0.35;
};

/// The light from one direction. `pixel` is how much of the sky a pixel spans, as an angle.
pub const sky_light := fn(sky: *Uniform, ray: f32x3, pixel: f32) -> f32x3 {
    let height := ray.y;
    let above := math.lerp(sky.horizon, sky.zenith, saturate(math.pow(saturate(height), sky.gradient)));
    let mut color := math.lerp(above, sky.ground, smoothstep(0.0, -sky.ground_blend, height));
    let sun_up := smoothstep(-sky.ground_blend, sky.ground_blend, sky.sun_direction.y);
    let moon_up := smoothstep(-sky.ground_blend, sky.ground_blend, sky.moon_direction.y);
    color += sky.sun_color * (disc_light(sky, ray, sky.sun_direction, sky.sun_halo) * sky.sun_intensity * sun_up);
    color += sky.moon_color * (disc_light(sky, ray, sky.moon_direction, sky.moon_halo) * sky.moon_intensity * moon_up);

    let visible := smoothstep(0.02, 0.18, height);
    if visible <= 0.0 {
        return color;
    }
    if sky.stars > 0.0 {
        color += f32x3.{ 1.0, 0.97, 0.9 } * (star_light(sky, ray, pixel) * sky.stars * visible);
        if sky.has_meteors > 0.0 {
            color += f32x3.{ 1.0, 0.95, 0.85 } * (meteor_light(sky, ray) * math.sqrt(sky.stars) * visible);
        }
    }
    if sky.cloud_coverage <= 0.0 and sky.streak_coverage <= 0.0 {
        return color;
    }

    let plane := ray.xz / math.max(height, 0.06);
    let toward_sun := math.pow(saturate(math.dot(ray, sky.sun_direction)), 6.0) * sun_up;
    let toward_moon := math.pow(saturate(math.dot(ray, sky.moon_direction)), 6.0) * moon_up;
    let toward := saturate(toward_sun + toward_moon);
    let light := (sky.sun_color * toward_sun + sky.moon_color * toward_moon) / math.max(toward_sun + toward_moon, 1e-4);
    let distant := (1.0 - smoothstep(0.02, 0.35, height)) * sky.cloud_haze;
    if sky.streak_coverage > 0.0 {
        let across: f32x2 = .{ -sky.wind.y, sky.wind.x };
        let carried: f32x2 = .{ math.dot(sky.cloud_offset, sky.wind), math.dot(sky.cloud_offset, across) };
        let at := f32x2.{ math.dot(plane, sky.wind) / sky.streak_stretch, math.dot(plane, across) } * sky.streak_scale
            + carried * (0.35 / sky.streak_stretch);
        let density := noise(at) * 0.65 + noise(at * 2.7 + 9.3) * 0.35;
        let edge := 1.0 - sky.streak_coverage;
        let body := smoothstep(edge, edge + 0.3, density) * 0.55;
        let streak := math.lerp(math.lerp(sky.cloud_color, light, toward * 0.6), color, distant);
        color = math.lerp(color, streak, body * visible);
    }
    if sky.cloud_coverage <= 0.0 {
        return color;
    }
    let at := plane * sky.cloud_scale + sky.cloud_offset;
    let density := cloud_density(at);
    let edge := 1.0 - sky.cloud_coverage;
    let softness := sky.cloud_softness;
    let body := smoothstep(edge, edge + softness, density);
    if body <= 0.0 {
        return color;
    }
    // A cloud is dark where it is thicker on the way to the light.
    let lit_from := math.normalize(sky.sun_direction.xz + 1e-4) * sun_up
        + math.normalize(sky.moon_direction.xz + 1e-4) * moon_up;
    let before := cloud_density(at + lit_from / math.max(math.length(lit_from), 1.0) * 0.12);
    let mut cloud := math.lerp(sky.cloud_color, sky.cloud_shade, smoothstep(-softness, softness, before - density));
    let core := smoothstep(edge + softness, edge + softness * 4.0, density);
    cloud = math.lerp(cloud, sky.cloud_shade * 0.8, core * toward * 0.6);
    cloud += light * (body * (1.0 - core) * toward * sky.cloud_rim);
    return math.lerp(color, math.lerp(cloud, color, distant), body * visible);
};

/// Under everything else, over the whole target. An orthographic camera sees one direction and so one colour.
@shader(.fragment)
pub const sky_fragment := fn(point: TargetPoint, @gpu.uniform(0) sky: *Uniform) -> @gpu.target(0) f32x4 {
    let at := point.uv * 2.0 - 1.0;
    let ray := math.normalize(
        sky.forward + sky.right * (at.x * sky.tangent * sky.aspect) + sky.up * (at.y * sky.tangent),
    );
    return .{ sky_light(sky, ray, math.length(gpu.fwidth(ray))), 1 };
};
