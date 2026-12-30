//! Effects over a finished scene that know how far each pixel is and which way its surface faces: what a program sets of
//! each, and its shader. `engine/render3d/stage` runs them.
//!
//! Every one takes the picture, the normals with the distance in their alpha, and an `Eye`, by which a pixel is a point of
//! the world again. A program's own pass does the same with `Stage.normals`.
scope effect;

const .{ convert, math, meta } := scope "std";
const gpu := scope "engine/gpu";
const .{ View } := scope "engine/render3d/camera";
const .{ Fog, fog_optical } := scope "engine/render3d/shading";
const .{ CASCADES_MAX } := scope "engine/render3d/shadow";
const .{ HEXAGON, highlight_weight, shimmer_pull } := scope "engine/render2d/post";

const Picture := gpu.Texture2D(f32x4);

// WHAT A PROGRAM SETS

/// Where things meet, a band of shade with an edge, as a painter puts it.
pub const ContactShade := struct {
    /// World units a thing shades around it, and the pixels it does so at least, so what is far keeps its band.
    radius: f32 = 0.75;
    radius_pixels: f32 = 32.0;
    /// Of the light it takes.
    strength: f32 = 0.45;
    /// How hidden a place is where the band begins, and how soft its edge is.
    band: f32 = 0.25;
    softness: f32 = 0.08;
} requires radius > 0.0 and radius_pixels >= 0.0 and softness > 0.0;

/// Corners and folds darken softly by how closed in they are.
pub const AmbientOcclusion := struct {
    radius: f32 = 0.5;
    /// How far behind a surface a place has to lie to be hidden by it.
    bias: f32 = 0.03;
    strength: f32 = 0.5;
    /// Places looked at for a pixel, up to 32.
    samples: u32 = 16;
} requires radius > 0.0 and bias >= 0.0 and samples > 0;

/// Every surface mirrors what is on the screen, a floor more the flatter it is seen.
pub const Reflections := struct {
    /// World units a ray goes.
    distance: f32 = 12.0;
    /// How thick everything is taken to be, which the picture does not say.
    thickness: f32 = 0.5;
    strength: f32 = 0.6;
    /// How much a surface mirrors that is looked at straight.
    head_on: f32 = 0.2;
    /// Of a ray, up to 64. The price goes with them.
    steps: u32 = 24;
} requires distance > 0.0 and thickness > 0.0 and steps > 0;

/// A drawn line around things and along their folds.
pub const Ink := struct {
    color: f32x4 = .{ 0.08, 0.07, 0.10, 1.0 };
    /// In pixels, up to 16.
    width: f32 = 2.0;
    /// How sharp a fold is that gets a line, in degrees.
    crease: f32 = 40.0;
    /// From where on it thins, and where it is gone.
    fade_start: f32 = 25.0;
    fade_end: f32 = 90.0;
} requires width >= 0.0;

/// What the camera's own motion smears. Things that move by themselves stay sharp.
pub const MotionBlur := struct {
    /// How long the shutter is open, in sixtieths of a second, however long the frame took.
    strength: f32 = 0.5;
    /// The longest smear, of the picture's size.
    longest: f32 = 0.04;
} requires strength >= 0.0 and longest > 0.0;

/// Sharp at a distance and soft before and behind it. `render2d.TiltShift` is sharp in a band of the picture instead.
pub const Focus := struct {
    /// From the eye, and how far around it all is sharp.
    distance: f32 = 10.0;
    range: f32 = 2.0;
    /// From there to where the blur is full, `.none` for twice the range.
    falloff: ?f32 = .none;
    /// Of the blur, in pixels, up to 24.
    radius: f32 = 10.0;
    /// Steps from sharp to soft, up to 16.
    layers: u32 = 3;
} requires range >= 0.0;

/// The air over a fire, about a point on x and z.
pub const HotColumn := struct {
    center: f32x2;
    radius: f32 = 1.0;
} requires radius > 0.0;

/// Air that shimmers where it is hot in the world. `render2d.HeatShimmer` does so on a part of the picture.
pub const HotAir := struct {
    /// Two heights of the world: full in the lower half between them, thinning over the upper.
    low: f32 = 0.0;
    high: f32 = 2.0;
    /// `.none` for all of the world between the heights.
    column: ?HotColumn = .none;
    /// The largest pull, as a part of the picture's height.
    strength: f32 = 0.004;
    /// Heights of the picture the ripples rise in a second, and how many there are down it.
    speed: f32 = 0.15;
    scale: f32 = 24.0;
    /// World units of it that have to lie between for the full pull.
    distance_full: f32 = 8.0;
} requires high > low and strength >= 0.0 and distance_full > 0.0;

/// Light that streams past whatever stands before the sun.
pub const LightShafts := struct {
    intensity: f32 = 0.35;
    /// How far they reach from the sun, 1 being all the way to a pixel.
    length: f32 = 0.9;
    /// How bright the sky has to be to throw them.
    threshold: f32 = 0.85;
} requires intensity >= 0.0 and length > 0.0;

/// Shown in the picture's place: what the effects read, or how much of one there is. The one asked for runs with what is
/// set, or with its defaults where it is off, and nothing runs after it. In the order of `Effects`, behind what they read.
pub const DebugView := enum u8 {
    /// As colours.
    normals;
    /// Near is white, 20 units are the middle grey.
    distance;
    /// Each shadow map's reach, red, green and blue from the nearest; what none covers is dark.
    cascades;
    /// White where it is open.
    contact;
    occlusion;
    /// What is mirrored, on black.
    reflections;
    /// Black on white.
    ink;
    /// Grey stands still; red goes right and green down.
    motion;
    /// White is as soft as it gets.
    focus;
    /// White shimmers most.
    hot_air;
    /// The light that is added.
    light_shafts;
};

/// All off, and what is off costs nothing. They run in this order.
pub const Effects := struct {
    contact: ?ContactShade = .none;
    occlusion: ?AmbientOcclusion = .none;
    reflections: ?Reflections = .none;
    ink: ?Ink = .none;
    motion_blur: ?MotionBlur = .none;
    focus: ?Focus = .none;
    hot_air: ?HotAir = .none;
    light_shafts: ?LightShafts = .none;
    view: ?DebugView = .none;
};

// FROM A PIXEL TO THE WORLD AND BACK

/// The camera and the fog a scene was drawn with.
@gpu.layout(.std140)
pub const Eye := struct {
    right: f32x3;
    /// Half the view's height at distance 1; 0 where rays are parallel.
    tangent: f32;
    up: f32x3;
    aspect: f32;
    forward: f32x3;
    /// Half the view's height where rays are parallel, else 0.
    half_height: f32;
    position: f32x3;
    fog_density: f32;
    fog_falloff: f32;
    fog_base: f32;
    /// One pixel, as a share of the picture.
    texel: f32x2;
};

pub const Eye.create := fn(view: *View, fog: *Fog) -> Eye {
    return .{
        right = view.basis.right,
        tangent = view.camera.tangent(),
        up = view.basis.up,
        aspect = view.aspect,
        forward = view.basis.forward,
        half_height = switch view.camera.lens {
            case .perspective(_): { 0.0 };
            case .orthographic(height): { height * 0.5 };
        },
        position = view.camera.position,
        fog_density = fog.density,
        fog_falloff = fog.falloff,
        fog_base = fog.base,
        texel = 1.0 / math.max(view.size, f32x2.{ 1, 1 }),
    };
};

/// What is seen at a place of the picture, `distance` from the eye.
pub const Eye.point := fn(eye: *Eye, uv: f32x2, distance: f32) -> f32x3 {
    let across := uv.x * 2.0 - 1.0;
    let above := 1.0 - uv.y * 2.0;
    if eye.half_height > 0.0 {
        let beside := eye.right * (across * eye.half_height * eye.aspect) + eye.up * (above * eye.half_height);
        // The distance is the eye's, and parallel rays start beside it.
        let along := math.sqrt(math.max(distance * distance - math.dot(beside, beside), 0.0));
        return eye.position + beside + eye.forward * along;
    }
    let ray := eye.forward + eye.right * (across * eye.tangent * eye.aspect) + eye.up * (above * eye.tangent);
    return eye.position + math.normalize(ray) * distance;
};

pub const Projected := struct {
    uv: f32x2;
    /// False behind the eye, where nothing is seen.
    is_ahead: b8;
};

pub const Eye.project := fn(eye: *Eye, point: f32x3) -> Projected {
    let toward := point - eye.position;
    let mut half := eye.half_height;
    if half <= 0.0 {
        let along := math.dot(toward, eye.forward);
        if along <= 1e-4 {
            return .{ uv = .{ 0, 0 }, is_ahead = false };
        }
        half = along * eye.tangent;
    }
    let across := math.dot(toward, eye.right) / (half * eye.aspect);
    let above := math.dot(toward, eye.up) / half;
    return .{ uv = .{ across * 0.5 + 0.5, 0.5 - above * 0.5 }, is_ahead = true };
};

/// How wide a pixel is in the world at a distance.
pub const Eye.pixel_size := fn(eye: *Eye, distance: f32) -> f32 {
    let half := if eye.half_height > 0.0 { eye.half_height } else { eye.tangent * distance };
    return 2.0 * half * eye.texel.y;
};

/// How much of a surface the fog leaves to be seen, 0 to 1. An effect on it fades with it.
pub const Eye.clearness := fn(eye: *Eye, point: f32x3, distance: f32) -> f32 {
    if eye.fog_density <= 0.0 {
        return 1.0;
    }
    let from := eye.position.y - eye.fog_base;
    let optical := fog_optical(eye.fog_density, distance, from, point.y - eye.fog_base, eye.fog_falloff);
    return gpu.saturate(math.exp(-optical));
};

/// The normal and the distance `offset` pixels from a pixel's middle.
pub const Eye.surface := fn(eye: *Eye, normals: Picture, pixel: f32x2, offset: f32x2) -> f32x4 {
    return normals.sample_level((pixel + offset) * eye.texel, 0.0);
};

/// The middle of the pixel under a place of a picture half as large.
const Eye.pixel_under := fn(eye: *Eye, uv: f32x2) -> f32x2 {
    let at := uv / eye.texel;
    return .{ math.floor(at.x) + 0.5, math.floor(at.y) + 0.5 };
};

/// Sixteen steps in four by four pixels, none beside its like, which a blur as wide takes out again.
const PATTERN: f32[16] = .{ 0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5 };

const pattern_at := fn(position: f32x2) -> f32 {
    let column := convert.truncate(u32, position.x) % 4;
    let row := convert.truncate(u32, position.y) % 4;
    return PATTERN[row * 4 + column] / 16.0;
};

/// The golden angle, so no two steps of a spiral line up.
const TURN: f32 = 2.39996;

const grey := fn(value: f32) -> gpu.Shaded {
    return .{ color = .{ value, value, value, 1 } };
};

// THE SHADE OF WHAT IS NEAR, gathered at half the size and laid over the picture at the whole

@gpu.layout(.std140)
pub const ContactUniform := struct {
    eye: Eye;
    radius: f32;
    radius_pixels: f32;
};

const CONTACT_TAPS: u32 = 8;
/// In pixels: nearer than the first the taps read the pixel itself, past the second they stop agreeing.
const CONTACT_NEAREST: f32 = 2.0;
const CONTACT_FARTHEST: f32 = 40.0;
/// Half of the taps where two things meet lie on open ground, and the rest see the thing aslant: a cube's foot is hidden
/// by a fifth on average.
const CONTACT_GAIN: f32 = 5.0;

@shader(.fragment)
pub const contact_gather := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) _: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) contact: *ContactUniform,
) -> gpu.Shaded {
    let eye := &contact.eye;
    let pixel := eye.pixel_under(input.uv);
    let middle := eye.surface(normals, pixel, .{ 0, 0 });
    if middle.w <= 0.0 {
        return grey(0.0);
    }
    let normal := math.normalize(middle.xyz);
    let position := eye.point(pixel * eye.texel, middle.w);
    let pixel_size := eye.pixel_size(middle.w);
    let radius := math.max(contact.radius, contact.radius_pixels * pixel_size);
    let reach := math.clamp(radius / pixel_size, CONTACT_NEAREST ..= CONTACT_FARTHEST);
    let turned := pattern_at(input.position.xy) * math.tau;
    let mut hidden: f32 = 0.0;
    for index in 0 .. CONTACT_TAPS {
        let step := convert.exact(f32, index);
        let angle := step * TURN + turned;
        let spread := math.sqrt((step + 0.5) / convert.exact(f32, CONTACT_TAPS)) * reach;
        // Whole pixels, so no tap mixes the distances of two surfaces.
        let offset: f32x2 = .{ math.round(math.cos(angle) * spread), math.round(math.sin(angle) * spread) };
        let tap := eye.surface(normals, pixel, offset);
        if tap.w <= 0.0 {
            continue;
        }
        let toward := eye.point((pixel + offset) * eye.texel, tap.w) - position;
        let away := math.length(toward);
        // A little less than it faces, so a floor does not shade itself.
        let facing := gpu.saturate(math.dot(normal, toward / math.max(away, 1e-4)) - 0.15);
        let near := gpu.saturate(away / radius);
        hidden += facing * (1.0 - near * near);
    }
    return grey(gpu.saturate(hidden / convert.exact(f32, CONTACT_TAPS) * CONTACT_GAIN));
};

pub const CONTACT_GATHER := gpu.shaders(gpu.fullscreen_vertex, contact_gather);

@gpu.layout(.std140)
pub const OcclusionUniform := struct {
    eye: Eye;
    radius: f32;
    bias: f32;
    samples: u32;
};

pub const OCCLUSION_SAMPLES_MAX: u32 = 32;

@shader(.fragment)
pub const occlusion_gather := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) _: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) occlusion: *OcclusionUniform,
) -> gpu.Shaded {
    let eye := &occlusion.eye;
    let pixel := eye.pixel_under(input.uv);
    let middle := eye.surface(normals, pixel, .{ 0, 0 });
    if middle.w <= 0.0 {
        return grey(0.0);
    }
    let normal := math.normalize(middle.xyz);
    let position := eye.point(pixel * eye.texel, middle.w);
    // Two axes in the surface, turned by the pattern. Any vector that is not the normal serves to find the first.
    let angle := pattern_at(input.position.xy) * math.tau;
    let aside: f32x3 = if math.abs(normal.z) < 0.99 { .{ 0, 0, 1 } } else { .{ 1, 0, 0 } };
    let first := math.normalize(math.cross(aside, normal));
    let tangent := first * math.cos(angle) + math.cross(normal, first) * math.sin(angle);
    let bitangent := math.cross(normal, tangent);
    let samples := math.clamp(occlusion.samples, 1 ..= OCCLUSION_SAMPLES_MAX);
    let mut hidden: f32 = 0.0;
    for index in 0 .. samples {
        // Up a half ball in a spiral, most of them near its middle, where a crease shows.
        let share := (convert.exact(f32, index) + 0.5) / convert.exact(f32, samples);
        let around := convert.exact(f32, index) * TURN;
        let outward := math.sqrt(share);
        let level := tangent * (math.cos(around) * outward) + bitangent * (math.sin(around) * outward);
        let direction := level + normal * math.sqrt(1.0 - share);
        let place := position + direction * (occlusion.radius * math.lerp(0.1, 1.0, share * share));
        let seen := eye.project(place);
        if not seen.is_ahead {
            continue;
        }
        let stored := normals.sample_level(seen.uv, 0.0).w;
        if stored <= 0.0 or stored > math.distance(place, eye.position) - occlusion.bias {
            continue;
        }
        // A wall far before the surface hides nothing of it.
        hidden += gpu.smoothstep(0.0, 1.0, occlusion.radius / math.max(math.abs(middle.w - stored), 1e-4));
    }
    return grey(gpu.saturate(hidden / convert.exact(f32, samples)));
};

pub const OCCLUSION_GATHER := gpu.shaders(gpu.fullscreen_vertex, occlusion_gather);

@gpu.layout(.std140)
pub const ShadeUniform := struct {
    eye: Eye;
    strength: f32;
    /// Where the shade begins and how soft its edge is, 0 for a shade as deep as a place is hidden.
    band: f32;
    softness: f32;
    /// Shows the shade alone.
    shows: u32;
};

/// How far apart two distances are to be two surfaces, as a share of them, so the shade of a wall stays on the wall.
const SURFACE_APART: f32 = 0.05;

@shader(.fragment)
pub const shade_apply := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.sampler(2) shades: Picture,
    @gpu.uniform(0) shade: *ShadeUniform,
) -> gpu.Shaded {
    let eye := &shade.eye;
    let color := picture.sample_level(input.uv, 0.0);
    let distance := eye.surface(normals, input.position.xy, .{ 0, 0 }).w;
    if distance <= 0.0 {
        return if shade.shows > 0 { grey(1.0) } else { .{ color } };
    }
    let mut sum: f32 = 0.0;
    let mut weight: f32 = 0.0;
    // Four by four, one for each step of the pattern.
    for index in 0 .. 16 {
        let at: f32x2 = .{ convert.exact(f32, index % 4) - 1.5, convert.exact(f32, index / 4) - 1.5 };
        let place := input.uv + at * eye.texel * 2.0;
        let beside := normals.sample_level(place, 0.0).w;
        if beside <= 0.0 {
            continue;
        }
        let share := gpu.saturate(1.0 - math.abs(beside - distance) / (distance * SURFACE_APART));
        sum += shades.sample_level(place, 0.0).x * share;
        weight += share;
    }
    let hidden := if weight > 0.0 { sum / weight } else { 0.0 };
    if shade.shows > 0 {
        return grey(1.0 - hidden);
    }
    let depth := if shade.softness > 0.0 {
        gpu.smoothstep(shade.band - shade.softness, shade.band + shade.softness, hidden)
    } else {
        hidden
    };
    let kept := 1.0 - depth * shade.strength * eye.clearness(eye.point(input.uv, distance), distance);
    return .{ color = .{ color.xyz * kept, color.w } };
};

pub const SHADE_APPLY := gpu.shaders(gpu.fullscreen_vertex, shade_apply);

// WHAT SURFACES MIRROR

@gpu.layout(.std140)
pub const ReflectionsUniform := struct {
    eye: Eye;
    /// What a ray that hits nothing brings back, from above and from below.
    sky: f32x3;
    distance: f32;
    ground: f32x3;
    thickness: f32;
    strength: f32;
    head_on: f32;
    steps: u32;
    shows: u32;
};

pub const REFLECTION_STEPS_MAX: u32 = 64;
/// How near the picture's border a hit begins to give way to the sky, since past it nothing is known.
const REFLECTION_BORDER: f32 = 0.12;

const border_fade := fn(at: f32) -> f32 {
    return gpu.smoothstep(0.0, REFLECTION_BORDER, at) * gpu.smoothstep(0.0, REFLECTION_BORDER, 1.0 - at);
};

@shader(.fragment)
pub const reflections_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) mirror: *ReflectionsUniform,
) -> gpu.Shaded {
    let eye := &mirror.eye;
    let color := picture.sample_level(input.uv, 0.0);
    let middle := normals.sample_level(input.uv, 0.0);
    if middle.w <= 0.0 {
        return if mirror.shows > 0 { grey(0.0) } else { .{ color } };
    }
    let normal := math.normalize(middle.xyz);
    let position := eye.point(input.uv, middle.w);
    let incoming := math.normalize(position - eye.position);
    let ray := incoming - normal * (2.0 * math.dot(incoming, normal));
    // Schlick's: all of it at a glance, hardly any looked at straight.
    let slant := 1.0 - gpu.saturate(-math.dot(normal, incoming));
    let share := gpu.saturate(math.lerp(math.pow(slant, 5.0), 1.0, mirror.head_on) * mirror.strength);
    let around := math.lerp(mirror.ground, mirror.sky, gpu.saturate(ray.y * 0.5 + 0.5));
    let steps := math.clamp(mirror.steps, 1 ..= REFLECTION_STEPS_MAX);
    let stride := mirror.distance / convert.exact(f32, steps);
    // Off the surface, so that a ray does not hit where it starts.
    let start := position + normal * (middle.w * 0.01);
    let mut mirrored := around;
    for step in 1 ..= steps {
        let place := start + ray * (stride * convert.exact(f32, step));
        let seen := eye.project(place);
        let is_inside := seen.uv.x >= 0.0 and seen.uv.x <= 1.0 and seen.uv.y >= 0.0 and seen.uv.y <= 1.0;
        if not seen.is_ahead or not is_inside {
            break;
        }
        let stored := normals.sample_level(seen.uv, 0.0).w;
        let behind := math.distance(place, eye.position) - stored;
        if stored > 0.0 and behind > 0.0 and behind < mirror.thickness {
            let hit := picture.sample_level(seen.uv, 0.0).xyz;
            mirrored = math.lerp(around, hit, border_fade(seen.uv.x) * border_fade(seen.uv.y));
            break;
        }
    }
    if mirror.shows > 0 {
        return .{ color = .{ mirrored * share, 1 } };
    }
    return .{ color = .{ math.lerp(color.xyz, mirrored * color.w, share), color.w } };
};

pub const REFLECTIONS := gpu.shaders(gpu.fullscreen_vertex, reflections_fragment);

// THE DRAWN LINE

@gpu.layout(.std140)
pub const InkUniform := struct {
    eye: Eye;
    color: f32x4;
    width: f32;
    crease_cosine: f32;
    fade_start: f32;
    fade_end: f32;
    shows: u32;
};

/// Opposite ones stand side by side, so the one across from a number is that number with its lowest bit turned.
const AROUND: f32x2[8] = .{
    .{ 1, 0 },
    .{ -1, 0 },
    .{ 0, 1 },
    .{ 0, -1 },
    .{ 0.7071, 0.7071 },
    .{ -0.7071, -0.7071 },
    .{ 0.7071, -0.7071 },
    .{ -0.7071, 0.7071 },
};

/// How much two normals turn past an angle, and a little beyond it fully, so a fold near it does not flicker.
const turn_between := fn(left: f32x3, right: f32x3, crease_cosine: f32) -> f32 {
    return 1.0 - gpu.smoothstep(crease_cosine - 0.25, crease_cosine, math.dot(left, right));
};

/// How much ink covers a pixel, 0 to 1.
///
/// An outline is where a neighbour lies much further away than the surface leads to expect, so the line lands on the
/// nearer of the two. What to expect is carried on from the neighbour across, straight in one over the distance as a
/// plane is, so a floor seen aslant climbs as fast as it likes without a line. The step has to hold seen back from beyond
/// the far side too: a surface that bends away climbs fast as well, but carried back it passes in front of this pixel.
/// Both allow for facets by how fast their side recedes.
///
/// A crease is a turn of the normal between two neighbours of one surface that still holds against the faces past them.
pub const InkUniform.at := fn(ink: *InkUniform, normals: Picture, pixel: f32x2) -> f32 {
    let eye := &ink.eye;
    let middle := eye.surface(normals, pixel, .{ 0, 0 });
    let distance := middle.w;
    if distance <= 0.0 {
        return 0.0;
    }
    let reach := ink.width * (1.0 - gpu.smoothstep(ink.fade_start, ink.fade_end, distance));
    if reach <= 0.05 {
        return 0.0;
    }
    let position := eye.point(pixel * eye.texel, distance);
    let facing := math.max(math.abs(math.dot(middle.xyz, math.normalize(eye.position - position))), 0.2);
    let outline_reach := math.max(reach, 1.0);
    let crease_reach := math.max(reach * 0.5, 1.0);
    let across := outline_reach * eye.pixel_size(distance);
    let margin := across + distance * 0.002;
    // What a plane at this angle gains over the reach, twice over.
    let steep := across / facing * 2.0 + distance * 0.002;

    let mut sides: f32[8] = .{ 0, 0, 0, 0, 0, 0, 0, 0 };
    for index in 0 .. 8 {
        sides[index] = eye.surface(normals, pixel, AROUND[index] * outline_reach).w;
    }
    let mut covered: f32 = 0.0;
    for index in u32.(0) .. 8 {
        let far := sides[index];
        let near := sides[index ^ 1];
        if far <= 0.0 {
            // Nothing behind it is always an edge.
            covered = math.max(covered, gpu.smoothstep(steep, steep * 2.0, distance));
            continue;
        }
        let mut expected := distance;
        let mut allowed := steep;
        if near > 0.0 and near < distance {
            let inverse := 2.0 / distance - 1.0 / near;
            if inverse <= 0.0 {
                // The plane goes past the horizon within the reach.
                continue;
            }
            expected = 1.0 / inverse;
            allowed = (expected - distance) * 3.0 + margin;
        }
        let mut edge := gpu.smoothstep(allowed, allowed * 2.0, far - expected);
        if edge <= covered {
            continue;
        }
        // Two places wholly past the edge, since the pixel on it is a mixture of both sides.
        let past := eye.surface(normals, pixel, AROUND[index] * (outline_reach * 2.0)).w;
        let beyond := eye.surface(normals, pixel, AROUND[index] * (outline_reach * 3.0)).w;
        if past > 0.0 and beyond > past {
            let inverse := 3.0 / past - 2.0 / beyond;
            let slack := (beyond - past) * 5.0 + margin;
            if inverse > 0.0 {
                edge *= gpu.smoothstep(slack, slack * 2.0, 1.0 / inverse - distance);
            }
        }
        covered = math.max(covered, edge);
    }
    // The two axes alone: the diagonals find no line that these miss.
    for axis in 0 .. 2 {
        let step := AROUND[axis * 2] * crease_reach;
        let left := eye.surface(normals, pixel, step);
        let right := eye.surface(normals, pixel, -step);
        if left.w <= 0.0 or right.w <= 0.0 {
            continue;
        }
        if math.abs((left.w + right.w) * 0.5 - distance) > math.abs(left.w - right.w) * 0.5 + margin {
            // They are not on this pixel's surface.
            continue;
        }
        let turned := turn_between(left.xyz, right.xyz, ink.crease_cosine);
        if turned <= covered {
            continue;
        }
        // A sliver of a ledge turns back within the reach and draws nothing, not a dash.
        let left_face := eye.surface(normals, pixel, step * 2.0).xyz;
        let right_face := eye.surface(normals, pixel, step * -2.0).xyz;
        let holds_left := turn_between(left_face, right.xyz, ink.crease_cosine);
        let holds_right := turn_between(left.xyz, right_face, ink.crease_cosine);
        covered = math.max(covered, math.min(turned, math.min(holds_left, holds_right)));
    }
    // Under a pixel wide a line gets fainter and not thinner.
    return covered * gpu.saturate(reach) * eye.clearness(position, distance);
};

@shader(.fragment)
pub const ink_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) ink: *InkUniform,
) -> gpu.Shaded {
    let covered := ink.at(normals, input.position.xy);
    if ink.shows > 0 {
        return grey(1.0 - covered);
    }
    let color := picture.sample_level(input.uv, 0.0);
    return .{ color = .{ math.lerp(color.xyz, ink.color.xyz * color.w, covered * ink.color.w), color.w } };
};

pub const INK := gpu.shaders(gpu.fullscreen_vertex, ink_fragment);

// THE SMEAR OF A CAMERA THAT MOVES

@gpu.layout(.std140)
pub const MotionUniform := struct {
    eye: Eye;
    /// The last frame's.
    view_projection: f32x4x4;
    /// Of what a pixel moved since then.
    scale: f32;
    longest: f32;
    shows: u32;
};

const MOTION_TAPS: u32 = 8;
/// The sky turns with the camera and does not move with it. So far off both hold.
const SKY_DISTANCE: f32 = 1000.0;

@shader(.fragment)
pub const motion_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) motion: *MotionUniform,
) -> gpu.Shaded {
    let stored := normals.sample_level(input.uv, 0.0).w;
    let position := motion.eye.point(input.uv, if stored > 0.0 { stored } else { SKY_DISTANCE });
    let clip := motion.view_projection * f32x4.{ position, 1 };
    let mut moved: f32x2 = .{ 0, 0 };
    // What was behind the camera has no place it came from.
    if clip.w > 1e-4 {
        let before: f32x2 = .{ clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5 };
        moved = (input.uv - before) * motion.scale;
    }
    let travelled := math.length(moved);
    if travelled > motion.longest {
        moved *= motion.longest / travelled;
    }
    if motion.shows > 0 {
        return .{ color = .{ moved / motion.longest * 0.5 + 0.5, 0.5, 1 } };
    }
    if travelled < motion.eye.texel.y * 0.5 {
        return .{ color = picture.sample_level(input.uv, 0.0) };
    }
    let mut sum: f32x4 = .{ 0, 0, 0, 0 };
    for index in 0 .. MOTION_TAPS {
        let share := (convert.exact(f32, index) + 0.5) / convert.exact(f32, MOTION_TAPS) - 0.5;
        sum += picture.sample_level(input.uv + moved * share, 0.0);
    }
    return .{ color = sum / convert.exact(f32, MOTION_TAPS) };
};

pub const MOTION := gpu.shaders(gpu.fullscreen_vertex, motion_fragment);

// WHAT IS OUT OF FOCUS, blurred at half the size and mixed in at the whole, where the edges are sharp

@gpu.layout(.std140)
pub const FocusUniform := struct {
    texel: f32x2;
    radius: f32;
    distance: f32;
    range: f32;
    falloff: f32;
    layers: f32;
    shows: u32;
};

/// How far out of focus a place is, 0 to 1, in steps, so a scene falls apart into a few flat planes.
const FocusUniform.amount := fn(focus: *FocusUniform, normals: Picture, uv: f32x2) -> f32 {
    let stored := normals.sample_level(uv, 0.0).w;
    if stored <= 0.0 {
        return 1.0;
    }
    let outside := math.abs(stored - focus.distance) - focus.range;
    return math.round(gpu.saturate(outside / focus.falloff) * focus.layers) / focus.layers;
};

@shader(.fragment)
pub const focus_blur := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) focus: *FocusUniform,
) -> gpu.Shaded {
    let reach := focus.amount(normals, input.uv) * focus.radius;
    let middle := picture.sample_level(input.uv, 0.0);
    let mut weight := highlight_weight(middle);
    let mut sum := middle * weight;
    if reach > 0.0 {
        for index in 0 .. 18 {
            let place := input.uv + HEXAGON[index] * reach * focus.texel;
            // What is sharp does not bleed into the blur behind it.
            let own := focus.amount(normals, place) * focus.radius;
            let color := picture.sample_level(place, 0.0);
            let covers := gpu.saturate(own - math.length(HEXAGON[index]) * reach + 1.0);
            let share := covers * highlight_weight(color);
            sum += color * share;
            weight += share;
        }
    }
    return .{ color = sum / weight };
};

pub const FOCUS_BLUR := gpu.shaders(gpu.fullscreen_vertex, focus_blur);

@shader(.fragment)
pub const focus_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.sampler(2) blurred: Picture,
    @gpu.uniform(0) focus: *FocusUniform,
) -> gpu.Shaded {
    let amount := focus.amount(normals, input.uv);
    if focus.shows > 0 {
        return grey(amount);
    }
    // The first layer takes the blur whole, so the step to it is a cut.
    let share := gpu.saturate(amount * focus.layers);
    let sharp := picture.sample_level(input.uv, 0.0);
    return .{ color = math.lerp(sharp, blurred.sample_level(input.uv, 0.0), share) };
};

pub const FOCUS := gpu.shaders(gpu.fullscreen_vertex, focus_fragment);

// HOT AIR

@gpu.layout(.std140)
pub const HotAirUniform := struct {
    eye: Eye;
    strength: f32;
    scale: f32;
    rise: f32;
    distance_full: f32;
    low: f32;
    high: f32;
    center: f32x2;
    /// 0 for all of the world between the heights.
    radius: f32;
    shows: u32;
};

/// None below the heights. It comes in over a twentieth of the way between them, so the ground's edge is no cut.
const HotAirUniform.layer := fn(air: *HotAirUniform, height: f32) -> f32 {
    let depth := air.high - air.low;
    let begun := gpu.smoothstep(air.low - depth * 0.05, air.low, height);
    return begun * (1.0 - gpu.smoothstep(air.low + depth * 0.5, air.high, height));
};

/// How much the air before a place shimmers. `distance` 0 is the sky.
const HotAirUniform.weight := fn(air: *HotAirUniform, uv: f32x2, distance: f32) -> f32 {
    let far := if distance > 0.0 { distance } else { SKY_DISTANCE };
    let position := air.eye.point(uv, far);
    if air.radius <= 0.0 {
        return air.layer(position.y) * gpu.smoothstep(0.0, air.distance_full, far);
    }
    // Where the line of sight comes nearest to the column, so what is seen through it shimmers too.
    let start := air.eye.point(uv, 0.0);
    let along := position - start;
    let flat := math.dot(along.xz, along.xz);
    let share := if flat > 1e-6 { gpu.saturate(math.dot(air.center - start.xz, along.xz) / flat) } else { 1.0 };
    let nearest := start + along * share;
    let column := 1.0 - gpu.smoothstep(air.radius * 0.5, air.radius, math.distance(nearest.xz, air.center));
    return column * air.layer(nearest.y) * gpu.smoothstep(0.0, air.distance_full, far * share);
};

@shader(.fragment)
pub const hot_air_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) air: *HotAirUniform,
) -> gpu.Shaded {
    let distance := normals.sample_level(input.uv, 0.0).w;
    let weight := air.weight(input.uv, distance);
    if air.shows > 0 {
        return grey(weight);
    }
    if weight <= 0.001 {
        return .{ color = picture.sample_level(input.uv, 0.0) };
    }
    let mut offset := shimmer_pull(input.uv, air.eye.aspect, air.scale, air.rise) * (air.strength * weight);
    // Pulled onto something nearer, a place takes that one's weight, so no near edge is dragged over the air behind it.
    let there := normals.sample_level(input.uv + offset, 0.0).w;
    if there > 0.0 and (distance <= 0.0 or there < distance) {
        offset *= air.weight(input.uv + offset, there);
    }
    return .{ color = picture.sample_level(input.uv + offset, 0.0) };
};

pub const HOT_AIR := gpu.shaders(gpu.fullscreen_vertex, hot_air_fragment);

// SHAFTS OF LIGHT, gathered at half the size

@gpu.layout(.std140)
pub const ShaftsUniform := struct {
    /// Where the sun is on the picture, or beside it.
    sun: f32x2;
    length: f32;
    threshold: f32;
    aspect: f32;
    intensity: f32;
    shows: u32;
};

const SHAFT_TAPS: f32 = 32.0;
/// What each tap counts of the one before it, so a shaft thins toward the sun.
const SHAFT_DECAY: f32 = 0.97;
/// A tap counts within a third of the picture's height around the sun.
const SHAFT_NEARNESS: f32 = 3.0;

@shader(.fragment)
pub const shafts_gather := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) shafts: *ShaftsUniform,
) -> gpu.Shaded {
    let stretch: f32x2 = .{ shafts.aspect, 1 };
    let stride := (shafts.sun - input.uv) * (shafts.length / SHAFT_TAPS);
    let offset := pattern_at(input.position.xy);
    // Only one run of taps lies near the sun, and the rest would add nothing.
    let away := math.length((input.uv - shafts.sun) * stretch);
    let near := 1.0 / (SHAFT_NEARNESS * math.max(away, 1e-6));
    let taps_whole := SHAFT_TAPS / shafts.length;
    let first := math.clamp(math.floor((1.0 - near) * taps_whole - offset) - 1.0, 0.0 ..= SHAFT_TAPS);
    let last := math.clamp(math.ceil((1.0 + near) * taps_whole - offset) + 1.0, 0.0 ..= SHAFT_TAPS);
    let mut sum: f32x3 = .{ 0, 0, 0 };
    let mut weight := math.pow(SHAFT_DECAY, first);
    for index in convert.truncate(u32, first) .. convert.truncate(u32, last) {
        let place := input.uv + stride * (convert.exact(f32, index) + offset);
        let nearness := gpu.saturate(1.0 - math.length((place - shafts.sun) * stretch) * SHAFT_NEARNESS);
        if normals.sample_level(place, 0.0).w <= 0.0 {
            let color := picture.sample_level(place, 0.0).xyz;
            let bright := gpu.smoothstep(shafts.threshold, shafts.threshold + 0.25, gpu.brightness(color));
            sum += color * (bright * nearness * nearness * weight);
        }
        weight *= SHAFT_DECAY;
    }
    return .{ color = .{ sum / SHAFT_TAPS, 1 } };
};

pub const SHAFTS_GATHER := gpu.shaders(gpu.fullscreen_vertex, shafts_gather);

@shader(.fragment)
pub const shafts_apply := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) gathered: Picture,
    @gpu.uniform(0) shafts: *ShaftsUniform,
) -> gpu.Shaded {
    let light := gathered.sample_level(input.uv, 0.0).xyz * shafts.intensity;
    if shafts.shows > 0 {
        return .{ color = .{ light, 1 } };
    }
    let color := picture.sample_level(input.uv, 0.0);
    // Light also shows where the scene left nothing.
    return .{ color = .{ color.xyz + light, gpu.saturate(color.w + gpu.brightness(light)) } };
};

pub const SHAFTS_APPLY := gpu.shaders(gpu.fullscreen_vertex, shafts_apply);

// WHAT THE EFFECTS READ, TO BE LOOKED AT

@gpu.layout(.std140)
pub const BuffersUniform := struct {
    eye: Eye;
    cascades: f32x4x4[CASCADES_MAX];
    cascade_count: u32;
    /// The number of a `DebugView`.
    shown: u32;
};

/// The distance shown as the middle grey.
const DISTANCE_GREY: f32 = 20.0;
const CASCADE_TINTS: f32x3[CASCADES_MAX] = .{ .{ 1, 0.35, 0.35 }, .{ 0.35, 1, 0.35 }, .{ 0.35, 0.35, 1 } };

@shader(.fragment)
pub const buffers_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: Picture,
    @gpu.sampler(1) normals: Picture,
    @gpu.uniform(0) buffers: *BuffersUniform,
) -> gpu.Shaded {
    let middle := buffers.eye.surface(normals, input.position.xy, .{ 0, 0 });
    let is_drawn := middle.w > 0.0;
    if buffers.shown == meta.enum_value(DebugView.normals) {
        return if is_drawn { .{ color = .{ middle.xyz * 0.5 + 0.5, 1 } } } else { grey(0.0) };
    }
    if buffers.shown == meta.enum_value(DebugView.distance) {
        return grey(if is_drawn { DISTANCE_GREY / (middle.w + DISTANCE_GREY) } else { 0.0 });
    }
    let color := picture.sample_level(input.uv, 0.0);
    if not is_drawn {
        return .{ color };
    }
    let position := buffers.eye.point(input.uv, middle.w);
    for index in 0 .. buffers.cascade_count {
        let clip := buffers.cascades[index] * f32x4.{ position, 1 };
        let at := clip.xyz / clip.w;
        if math.abs(at.x) <= 1.0 and math.abs(at.y) <= 1.0 and at.z >= 0.0 and at.z <= 1.0 {
            return .{ color = .{ color.xyz * CASCADE_TINTS[index], color.w } };
        }
    }
    return .{ color = .{ color.xyz * 0.4, color.w } };
};

pub const BUFFERS := gpu.shaders(gpu.fullscreen_vertex, buffers_fragment);

// THE FINISHED PICTURE

@shader(.fragment)
const show_fragment := fn(input: gpu.FullscreenVarying, @gpu.sampler(0) picture: Picture) -> gpu.Shaded {
    return .{ color = picture.sample_level(input.uv, 0.0) };
};

pub const SHOW := gpu.shaders(gpu.fullscreen_vertex, show_fragment);
