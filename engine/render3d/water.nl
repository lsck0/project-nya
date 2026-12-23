//! Water: a mesh whose surface runs in waves, clear over a shallow bed and dark over a deep one, with ripples, foam,
//! the sky in it and the sun glittering on it.
//!
//! The mesh's vertex colour says how high the waves may go there, its red, and how near the shore is, its alpha.
scope water;

const .{ gpu, math } := scope "std";
const .{ Vertex } := scope "engine/asset";
const field := scope "engine/field";
const .{ Cell, Lamp } := scope "engine/render3d/light";
const .{ Surface, reflect } := scope "engine/render3d/shader";
const .{ saturate, smoothstep } := scope "engine/gpu";
const .{ Base, Shading, shade, surface } := scope "engine/render3d/shading";
const .{ Projection } := scope "engine/render3d/surface";

pub const Water := struct {
    /// The numbers a body floats on, `field.Waves.height`, given the same seconds.
    waves: field.Waves = .{};
    /// What the water takes from light, and how much it hides, in its alpha.
    deep: f32x4 = .{ 0.02, 0.1, 0.14, 0.85 };
    shallow: f32x4 = .{ 0.1, 0.3, 0.34, 0.35 };
    /// The light through a crest, and how far it takes it, in the alpha.
    scatter: f32x4 = .{ 0.3, 0.86, 0.78, 0.55 };
    /// Over 1, since foam scatters more light than any painted white.
    foam_color: f32x3 = .{ 1.6, 1.56, 1.48 };
    /// How much of the shore's weight the foam band takes.
    foam: f32 = 0.12;
    /// How much the true depth over the bed draws the shore's foam, 0 to 1. It reads the scene's distances.
    depth_foam: f32 = 0.0;
    /// How solid it is where it shows no scene behind it.
    opacity: f32 = 0.85;
    /// How far it bends the scene behind it, 0 to 1.
    refraction: f32 = 0.0;
    /// How much of the sky it mirrors, 0 to 1, drawn into a texture of its own.
    reflection: f32 = 0.0;
    /// How bright the sun's path and its glints are, 0 to 1.
    glints: f32 = 0.0;
};

/// How far the waves carry any point, for the sphere the mesh is culled by.
pub const Water.reach := fn(water: *Water) -> f32 {
    return water.waves.amplitude * (field.water.WAVE_PEAK + water.waves.choppiness);
};

@gpu.layout(.std140)
pub const Placement := struct {
    model: f32x4x4;
    flow: f32x3;
    speed: f32;
    amplitude: f32;
    frequency: f32;
    choppiness: f32;
    seconds: f32;
};

pub const Placement.create := fn(water: *Water, model: f32x4x4, seconds: f32) -> Placement {
    let waves := &water.waves;
    return .{
        model,
        flow = waves.flow,
        speed = waves.speed,
        amplitude = waves.amplitude,
        frequency = waves.frequency,
        choppiness = waves.choppiness,
        seconds,
    };
};

@gpu.layout(.std140)
pub const Look := struct {
    /// One pixel, as a share of the target.
    texel: f32x2 = .{ 0, 0 };
    /// 1 where the scene behind was copied, and where distances can be read.
    has_scene: f32 = 0.0;
    has_distance: f32 = 0.0;
    deep: f32x4;
    shallow: f32x4;
    scatter: f32x4;
    foam_color: f32x3;
    foam: f32;
    /// What it mirrors without a mirrored sky.
    mirror: f32x3;
    /// 0 as well where no sky was drawn mirrored for this scene.
    reflection: f32;
    direction: f32x2;
    speed: f32;
    seconds: f32;
    depth_foam: f32;
    opacity: f32;
    refraction: f32;
    glints: f32;
    /// How far the foam has moved along `direction`, in cells, under `DRIFT_WRAP`.
    drift: f32;
};

/// Where the foam's drift starts over, or the noise would run out of whole numbers, `field.water.CELL_MAX`. The foam's
/// pattern jumps there, once in four and a half hours at a speed of 1.
const DRIFT_WRAP: f32 = 4096.0;

pub const Look.create := fn(water: *Water, mirror: f32x3, seconds: f32) -> Look {
    let drift := seconds * water.waves.speed * 0.25;
    return .{
        deep = water.deep,
        shallow = water.shallow,
        scatter = water.scatter,
        foam_color = water.foam_color,
        foam = water.foam,
        mirror,
        reflection = saturate(water.reflection),
        direction = math.normalize_or(water.waves.flow.xz, .{ 1, 0 }),
        speed = water.waves.speed,
        seconds,
        depth_foam = saturate(water.depth_foam),
        opacity = saturate(water.opacity),
        refraction = saturate(water.refraction),
        glints = saturate(water.glints),
        drift = drift - math.floor(drift / DRIFT_WRAP) * DRIFT_WRAP,
    };
};

pub const WaterPoint := struct {
    @gpu.position position: f32x4;
    normal: f32x3;
    world: f32x3;
    /// 1 at the shore, and at a crest.
    shore: f32;
    crest: f32;
};

@shader(.vertex)
pub const water_vertex := fn(
    vertex: Vertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.uniform(1) placement: *Placement,
) -> WaterPoint {
    let rest := (placement.model * f32x4.{ vertex.position, 1 }).xyz;
    // The red of the vertex colour stills the waves in narrows and along banks.
    let waves: field.Waves = .{
        flow = placement.flow,
        speed = placement.speed,
        amplitude = placement.amplitude * math.max(vertex.color.x, 0.0),
        frequency = placement.frequency,
        choppiness = placement.choppiness,
    };
    let height := waves.height(rest.xz, placement.seconds);
    let slope := waves.slope(rest.xz, placement.seconds);
    let pinch := waves.pinch(rest.xz, placement.seconds);
    let world := rest + f32x3.{ pinch.x, height, pinch.y };
    return .{
        position = projection.view_projection * f32x4.{ world, 1 },
        normal = math.normalize(f32x3.{ -slope.x, 1, -slope.y }),
        world,
        shore = vertex.color.w,
        crest = if waves.amplitude > 1e-5 { height / (waves.amplitude * field.water.WAVE_PEAK) } else { 0.0 },
    };
};

/// Two layers, the fine one warped by the broad one, so neither shows its grid.
const ripples := fn(at: f32x2) -> f32x2 {
    const FINE: f32 = 2.7;
    const FINE_SHARE: f32 = 0.45;
    let broad := field.water.noise(at);
    let fine := field.water.noise(at * FINE + broad.slope * 0.35);
    return broad.slope + fine.slope * (FINE * FINE_SHARE);
};

/// The span of noise that opens gaps in the foam band.
const GAP_LOW: f32 = 0.25;
const GAP_HIGH: f32 = 0.6;

/// Ripples run along the current in two layers that fade into each other before either has drifted out of shape.
const RIPPLE_SECONDS: f32 = 6.0;
const RIPPLE_CELLS: f32 = 0.9;
const RIPPLE_STRENGTH: f32 = 0.22;
const RIPPLE_STRETCH: f32 = 1.7;
/// World units of depth over which the shore's foam and the water's colour change.
const DEPTH_SHORE: f32 = 0.75;
const DEPTH_COLOR: f32 = 2.0;

@shader(.fragment)
pub const water_fragment := fn(
    point: WaterPoint,
    @gpu.uniform(0) shading: *Shading,
    @gpu.uniform(1) look: *Look,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.sampler(0) scene: gpu.Texture2D(f32x4),
    @gpu.sampler(1) mirrored_sky: gpu.Texture2D(f32x4),
    @gpu.sampler(2) distances: gpu.Texture2D(f32x4),
) -> Surface {
    let ground := point.world.xz;
    let shore := saturate(point.shore);
    let across: f32x2 = .{ -look.direction.y, look.direction.x };

    // The ripples, and how much of them a pixel can still show.
    let flow := field.water.flow(look.seconds, RIPPLE_SECONDS);
    let at := f32x2.{ math.dot(ground, look.direction) * RIPPLE_STRETCH, math.dot(ground, across) } * RIPPLE_CELLS;
    let scroll: f32x2 = .{ look.speed * RIPPLE_STRETCH * RIPPLE_CELLS, 0 };
    let rippled := math.lerp(
        ripples(at - scroll * flow.phase_first),
        ripples(at - scroll * flow.phase_second + 17.0),
        flow.blend,
    );
    let slope := (look.direction * (rippled.x * RIPPLE_STRETCH) + across * rippled.y) * (RIPPLE_CELLS * RIPPLE_STRENGTH);
    let tilt: f32x3 = .{ -slope.x, 0, -slope.y };
    let footprint := math.length(gpu.fwidth(at)) / 0.22;
    let normal := math.normalize(point.normal + tilt / (1.0 + footprint * footprint));

    let toward := shading.eye - point.world;
    let distance := math.length(toward);
    let view := toward / distance;
    let uv := point.position.xy * look.texel;
    let bed := if look.has_distance > 0.0 { distances.sample_level(uv, 0.0).w } else { 0.0 };
    let has_bed := bed > 0.0;
    let depth := math.max(bed - distance, 0.0) * saturate(view.y);

    // The body: light through deep or shallow water, and through a crest with the sun behind it.
    let shallowness := if has_bed { math.max(shore, 1.0 - smoothstep(0.0, DEPTH_COLOR, depth)) } else { shore };
    let murk := math.lerp(look.deep.w, look.shallow.w, shallowness);
    let sunward := saturate(math.dot(-view, shading.sun_direction) * 0.5 + 0.5);
    let through := look.scatter.w * smoothstep(0.1, 1.0, point.crest) * math.lerp(0.4, 1.0, sunward);
    let body := math.lerp(
        math.lerp(look.deep.xyz, look.shallow.xyz, shallowness * shallowness),
        look.scatter.xyz,
        saturate(through),
    );
    let base: Base = .{ color = body, normal, gloss = shading.highlight };
    let lit := shade(shading, cells, lamps, base, point.world, 1.0);

    // The scene behind, fading in from the waterline.
    let clear := if has_bed { smoothstep(0.0, DEPTH_COLOR * 0.08, depth) } else { 1.0 };
    let mut color := lit;
    if look.has_scene > 0.0 {
        let bent := math.clamp(uv + normal.xz * (look.refraction * 0.05), look.texel ..= 1.0 - look.texel);
        let there := if look.has_distance > 0.0 { distances.sample_level(bent, 0.0).w } else { 0.0 };
        // What stands in front of the water is not seen through it.
        let is_before := there > 0.0 and there < distance;
        let behind := scene.sample(if is_before { uv } else { bent }).xyz;
        let tinted := behind * math.lerp(f32x3.{ 1, 1, 1 }, body * 1.5, clear * 0.85);
        color = math.lerp(tinted, lit, murk * clear);
    }

    // The mirror, stronger at a flat view.
    let slant := 1.0 - saturate(math.dot(normal, view));
    let fresnel := slant * slant * slant * slant * 0.5;
    let mut mirror := look.mirror;
    if look.reflection > 0.0 {
        let bent := math.clamp(uv + math.normalize(point.normal + tilt).xz * 0.08, f32x2.{ 0, 0 } ..= f32x2.{ 1, 1 });
        mirror = math.lerp(mirror, mirrored_sky.sample(bent).xyz, look.reflection);
    }
    color = math.lerp(color, mirror, fresnel * clear);

    // The sun's path, and the glints on it.
    let sunlight := shading.sun_color * shading.intensity;
    let path := saturate(math.dot(reflect(-view, normal), shading.sun_direction));
    let steeper := math.normalize(point.normal + tilt * 2.0);
    let spark := saturate(math.dot(reflect(-view, steeper), shading.sun_direction));
    let sparks_at := ground * 5.0;
    let fits := saturate(1.5 - math.length(gpu.fwidth(sparks_at)));
    let sparks := field.water.glint(sparks_at, look.seconds, math.pow(spark, 40.0)) * fits * smoothstep(
        0.8,
        0.96,
        path,
    );
    color += sunlight * ((math.pow(path, 14.0) * 0.22 + sparks * 1.6) * look.glints);

    // Foam, along the shore and torn off the crests.
    let drift := look.direction * look.drift;
    let foam_at := ground * 1.9 - drift;
    let grain := (field.water.noise(foam_at).value + field.water.noise(foam_at * 2.3).value * 0.5) / 1.5;
    let band := smoothstep(1.0 - math.max(look.foam, 1e-3), 1.0, shore) * smoothstep(
        GAP_LOW,
        GAP_HIGH,
        grain + shore * 0.5,
    );
    let mut foam := band;
    if has_bed {
        let lapping := field.water.foam_shore(depth, DEPTH_SHORE, look.seconds, grain) * smoothstep(0.0, 0.1, depth);
        foam = math.lerp(band, math.max(band, lapping), look.depth_foam);
    }
    let patches := field.water.noise(ground * 0.16 - drift).value;
    foam = saturate(math.max(foam, field.water.foam_crest(point.crest, 0.6, 0.25, patches * grain * 2.0)));
    let sun_on_foam := (1.0 - shading.ambient) * saturate(shading.sun_direction.y * 0.5 + 0.5);
    let foam_light := math.lerp(shading.bounce, shading.sky, 0.9) * shading.ambient + sunlight * sun_on_foam;
    color = math.lerp(color, look.foam_color * foam_light, foam);

    let solid := if look.has_scene > 0.0 { 1.0 } else { look.opacity };
    return surface(shading, color, math.lerp(solid, 1.0, foam), normal, point.world);
};
