//! How a surface is lit. Flat, drawn colour rather than physics: a sun in bands or a smooth gradient, a sky's ambient,
//! lamps, one hard highlight, a rim, shadows, weather on the ground, fog and a soft shoulder for what glows.
//!
//! `Shading` is the uniform and the functions below are the shader, one declaration for both sides, so a pixel can be
//! computed on the CPU and compared.
scope shading;

const .{ convert, gpu, math } := scope "std";
const field := scope "engine/field";
const ground_field := scope "engine/field/ground";
const .{ CASCADES_MAX, Cascade, Shadows } := scope "engine/render3d/shadow";
const .{ CELL_LIGHTS, CELLS, Cell, Grid, Lamp, Sun } := scope "engine/render3d/light";
const .{ Surface, cloud_body, crisp, noise } := scope "engine/render3d/shader";
const .{ brightness, saturate, smoothstep } := scope "engine/gpu";


pub const Material := struct {
    /// How strong the one hard-edged highlight is, 0 to 1.
    highlight: f32 = 0.0;
    /// How soft the shading's three bands meet, 0 to 1. From one half up they fade into a gradient.
    softness: f32 = 1.0;
    /// How bright the silhouette's rim is, 0 to 1.
    rim: f32 = 0.5;
    /// How much of its own colour a surface adds whatever the light. Above 1 it blooms.
    glow: f32 = 0.0;
    /// How dark tightly curved edges go, 0 to 1. A crease between flat faces is the ink's, which reads the normals.
    edge: f32 = 0.0;
    /// Above 0 the surface is glass that bends the view through it, up to 1.
    refraction: f32 = 0.0;
    /// How much glass blurs that view, 0 to 1.
    blur: f32 = 0.0;
} requires highlight >= 0.0
    and highlight <= 1.0
    and softness >= 0.0
    and softness <= 1.0
    and glow >= 0.0
    and edge >= 0.0
    and edge <= 1.0;

pub const Fog := struct {
    color: f32x3 = .{ 0.66, 0.72, 0.78 };
    /// How fast it closes in per world unit. 0 is no fog and costs nothing.
    density: f32 = 0.0;
    /// How fast it thins above `base`, gathered along the whole ray: a peak keeps the haze of the low air it is seen
    /// through.
    falloff: f32 = 0.0;
    base: f32 = 0.0;
    /// How far it takes the sun's colour when looking into the sun, 0 to 1.
    sun: f32 = 0.0;
    /// How many times sooner than by the fog a far surface takes its hue, at the brightness it had.
    aerial: f32 = 0.0;
} requires density >= 0.0 and falloff >= 0.0 and sun >= 0.0 and sun <= 1.0;

/// How much fog lies between the eye and a point, 0 for none. What gets through is `exp` of its negative.
pub const Fog.optical := fn(fog: *Fog, distance: f32, eye: f32, height: f32) -> f32 {
    return fog_optical(fog.density, distance, eye - fog.base, height - fog.base, fog.falloff);
};

/// How far one sees at the eye's height until `hidden` of a surface is lost, for a program that stops drawing there.
pub const Fog.reach := fn(fog: *Fog, eye: f32, hidden: f32, farthest: f32) -> f32
requires hidden > 0.0 and hidden < 1.0 and farthest > 0.0
{
    let unit := fog.optical(1.0, eye, eye);
    return if unit > 0.0 { math.min(-math.ln(1.0 - hidden) / unit, farthest) } else { farthest };
};

/// How the weather on the ground looks. `Ground` says where it lies.
pub const Weathering := struct {
    snow: f32x3 = .{ 0.93, 0.95, 1.0 };
    /// How far a soaked surface darkens, 0 to 1.
    wet_darkening: f32 = 0.35;
    /// How far standing water takes the sky's colour, 0 to 1.
    puddle_sky: f32 = 0.7;
};

/// The eight bytes of a `field.GroundCell` as a shader reads them, which has no numbers of 8 bits: its four last fields
/// are one word.
@gpu.layout(.std430)
pub const GroundCell := struct {
    /// The height below which the column is sheltered.
    cover: f32;
    /// How wet, how flooded and how snowed in, a byte each from the lowest.
    lying: u32;
};

/// What lies on the ground, as `world.Ground` keeps it.
pub const Ground := struct {
    grid: *field.GroundGrid;
    look: Weathering = .{};
};

/// The shade of the clouds `Sky` draws, given the same numbers.
pub const CloudShadow := struct {
    /// How dark it is under a cloud, 0, which costs nothing, to 1.
    strength: f32 = 0.0;
    coverage: f32 = 0.5;
    scale: f32 = 1.0;
    softness: f32 = 0.1;
    offset: f32x2 = .{ 0, 0 };
    /// World units the clouds float over the origin.
    height: f32 = 300.0;
} requires strength >= 0.0 and strength <= 1.0 and softness > 0.0 and height > 0.0;

/// Everything but the material that a scene's surfaces share.
pub const Surroundings := struct {
    sun: Sun = .{};
    fog: Fog = .{};
    shadows: Shadows = .{};
    ground: ?Ground = .none;
    clouds: CloudShadow = .{};
};

@gpu.layout(.std140)
pub const Shading := struct {
    /// From a surface to the sun, of length 1.
    sun_direction: f32x3;
    ambient: f32;
    sun_color: f32x3;
    intensity: f32;
    eye: f32x3;
    highlight: f32;
    softness: f32;
    rim: f32;
    glow: f32;
    edge: f32;
    lamp_origin: f32x2;
    lamp_cells_per_unit: f32;
    /// 0 skips the lamps.
    lamp_count: u32;
    /// 0 skips the shadow maps.
    shadow_strength: f32;
    /// One texel of one map, as a share of its side.
    shadow_texel: f32;
    shadow_bias: f32;
    cascade_count: u32;
    cascades: f32x4x4[CASCADES_MAX];
    /// Half of each cascade's width in world units; the last lane is spare.
    cascade_extents: f32x4;
    fog_color: f32x3;
    fog_density: f32;
    fog_falloff: f32;
    fog_base: f32;
    fog_sun: f32;
    fog_aerial: f32;
    sky: f32x3;
    wet_darkening: f32;
    bounce: f32x3;
    puddle_sky: f32;
    /// Multiplied into light that reaches a surface without the sun.
    shade_tint: f32x3;
    /// 0 skips the ground.
    ground_is_known: u32;
    snow: f32x3;
    ground_cells_per_unit: f32;
    ground_origin: f32x2;
    cloud_offset: f32x2;
    cloud_shadow: f32;
    cloud_coverage: f32;
    cloud_softness: f32;
    cloud_scale: f32;
    cloud_height: f32;
};

/// `cascades` are those drawn this frame, none where nothing casts.
pub const Shading.create := fn(around: *Surroundings, eye: f32x3, lamps: *Grid, cascades: Slice(*Cascade)) -> Shading
requires cascades.count <= convert.exact(u64, CASCADES_MAX)
{
    let sun := &around.sun;
    let shadows := &around.shadows;
    let clouds := &around.clouds;
    let weathering := if let .some(ground) := &around.ground { ground.look } else { Weathering.{} };
    let mut shading: Shading = .{
        sun_direction = -math.normalize(sun.direction),
        ambient = sun.ambient,
        sun_color = sun.color,
        intensity = sun.intensity,
        eye,
        highlight = 0.0,
        softness = 1.0,
        rim = 0.0,
        glow = 0.0,
        edge = 0.0,
        lamp_origin = lamps.origin,
        lamp_cells_per_unit = lamps.cells_per_unit,
        lamp_count = convert.exact(u32, lamps.lamps.count),
        shadow_strength = if cascades.count > 0 { shadows.strength } else { 0.0 },
        shadow_texel = 1.0 / convert.exact(f32, shadows.map_size),
        shadow_bias = shadows.bias,
        cascade_count = convert.exact(u32, cascades.count),
        cascades = .{ f32x4x4.identity, f32x4x4.identity, f32x4x4.identity },
        cascade_extents = .{ 0, 0, 0, 0 },
        fog_color = around.fog.color,
        fog_density = around.fog.density,
        fog_falloff = around.fog.falloff,
        fog_base = around.fog.base,
        fog_sun = around.fog.sun,
        fog_aerial = around.fog.aerial,
        sky = sun.sky.or(sun.color),
        wet_darkening = weathering.wet_darkening,
        bounce = sun.ground.or(sun.color),
        puddle_sky = weathering.puddle_sky,
        shade_tint = shade_tint(shadows.tint),
        ground_is_known = 0,
        snow = weathering.snow,
        ground_cells_per_unit = 1.0,
        ground_origin = .{ 0, 0 },
        cloud_offset = clouds.offset,
        cloud_shadow = if clouds.coverage > 0.0 { clouds.strength } else { 0.0 },
        cloud_coverage = saturate(clouds.coverage),
        cloud_softness = clouds.softness,
        cloud_scale = clouds.scale,
        cloud_height = clouds.height,
    };
    for index in 0 .. cascades.count {
        shading.cascades[index] = cascades[index].view_projection;
        shading.cascade_extents[index] = cascades[index].extent;
    }
    if let .some(ground) := &around.ground {
        shading.ground_is_known = 1;
        shading.ground_origin = ground.grid.origin;
        shading.ground_cells_per_unit = 1.0 / ground.grid.cell_size;
    }
    return shading;
};

/// The same surroundings on another surface.
pub const Shading.with := fn(shading: *Shading, material: *Material) -> Shading {
    let mut worn := *shading;
    worn.highlight = material.highlight;
    worn.softness = material.softness;
    worn.rim = material.rim;
    worn.glow = material.glow;
    worn.edge = material.edge;
    return worn;
};

/// The hue at a brightness of 1, so shade turns toward it without going darker.
const shade_tint := fn(tint: f32x4) -> f32x3 {
    let bright := brightness(tint.xyz);
    if bright <= 0.0 {
        return .{ 1, 1, 1 };
    }
    return math.lerp(f32x3.{ 1, 1, 1 }, tint.xyz / bright, saturate(tint.w));
};

// THE SUN

const BANDS: f32 = 3.0;

/// How lit a surface is by a light in one direction. The cosine is spread over 0 to 1, not cut at 0, or half of
/// everything would be one flat dark; the bands' edges are smoothed, or they crawl as a thing turns.
pub const banded := fn(normal: f32x3, toward: f32x3, softness: f32) -> f32 {
    let wrapped := math.dot(normal, toward) * 0.5 + 0.5;
    let band := math.floor(wrapped * BANDS);
    let width := math.clamp(softness * 0.5, 0.02 ..= 0.5);
    let stepped := saturate((band + smoothstep(0.5 - width, 0.5 + width, wrapped * BANDS - band)) / BANDS);
    return math.lerp(stepped, wrapped, smoothstep(0.5, 1.0, softness));
};

// SHADOWS

/// How far the soft edge reaches to either side, as a share of the first cascade's half width, so it is as soft in every
/// cascade and at any map size.
const PENUMBRA: f32 = 0.006;
/// The filter's reach in texels. Under the least a texel shows as a step; the most is what `GATHERS_MAX` covers.
const REACH_MIN: f32 = 1.5;
const REACH_MAX: f32 = 4.0;
/// How far a sample is lifted along the normal, in texels. A surface shades itself by an error of up to a texel
/// sideways, and lifting takes that away at its source, so the depth bias stays small and shadows stay attached.
const LIFT: f32 = 1.25;
/// How much of a cascade's outer edge fades into the next one.
const CASCADE_FADE: f32 = 0.15;
/// The cosine to the sun at which shadows are fully there; below it the bands alone darken.
const TERMINATOR: f32 = 0.12;

/// What one pixel spans of the world, across and down. Taken once, outside every branch, where a derivative is defined.
const Footprint := struct {
    across: f32x3;
    down: f32x3;
};

/// How many texels of a cascade the pixel spans along its longer side.
const footprint_texels := fn(shading: *Shading, cascade: u32, pixel: Footprint) -> f32 {
    let scale := 0.5 / shading.shadow_texel;
    let across := (shading.cascades[cascade] * f32x4.{ pixel.across, 0 }).xy * scale;
    let down := (shading.cascades[cascade] * f32x4.{ pixel.down, 0 }).xy * scale;
    return math.max(math.length(across), math.length(down));
};

/// How far out a cascade is read: past it the filter would reach over the map's side.
const cascade_edge := fn(shading: *Shading) -> f32 {
    return 1.0 - shading.shadow_texel * (REACH_MAX + 2.0) * 2.0;
};

const Placed := struct {
    /// `cascade_count` where no map covers the point.
    cascade: u32;
    projected: f32x3;
};

/// The sharpest cascade whose volume holds the point, by its place in the volume and not by its distance, or shadows
/// come and go as the camera moves. One whose texels are finer than the filter can gather over a pixel is passed over,
/// as a mip level is: thin shadows on far ground broke into dashes that crawled.
const cascade_for := fn(shading: *Shading, position: f32x3, pixel: Footprint) -> Placed {
    let edge := cascade_edge(shading);
    let mut placed: Placed = .{ cascade = shading.cascade_count, projected = .{ 0, 0, 0 } };
    for cascade in 0 .. shading.cascade_count {
        let projected := (shading.cascades[cascade] * f32x4.{ position, 1 }).xyz;
        let is_inside := math.max(math.abs(projected.x), math.abs(projected.y)) <= edge
            and projected.z >= 0.0
            and projected.z <= 1.0;
        if is_inside {
            placed = .{ cascade, projected };
            if 0.5 * footprint_texels(shading, cascade, pixel) <= REACH_MAX {
                break;
            }
        }
    }
    return placed;
};

/// How much of the sun one cascade lets through, 0 to 1: every texel within the penumbra compared, then weighed by a
/// tent around the point, so the edge slides between texels instead of stepping.
const cascade_visibility := fn(
    shading: *Shading,
    shadow_map: gpu.Texture2D(f32),
    cascade: u32,
    position: f32x3,
    normal: f32x3,
    slope: f32,
    pixel: Footprint,
) -> f32 {
    let texel := shading.shadow_texel;
    let texel_world := 2.0 * shading.cascade_extents[cascade] * texel;
    let lifted := position + normal * (texel_world * LIFT * (0.25 + slope));
    let projected := (shading.cascades[cascade] * f32x4.{ lifted, 1 }).xyz;
    let is_outside := projected.z > 1.0
        or projected.z < 0.0
        or math.abs(projected.x) > 1.0
        or math.abs(projected.y) > 1.0;
    // What no map recorded is lit.
    if is_outside {
        return 1.0;
    }
    let penumbra := PENUMBRA * shading.cascade_extents[0] / math.max(texel_world, 1e-6);
    let reach := math.clamp(
        math.max(penumbra, 0.5 * footprint_texels(shading, cascade, pixel)),
        REACH_MIN ..= REACH_MAX,
    );
    let depth := projected.z - shading.shadow_bias * (1.0 + slope * 4.0);
    // In texels, a texel's middle on a whole number.
    let at := f32x2.{ projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5 } / texel - 0.5;
    let gathers := math.ceil(reach);
    let first: f32x2 = .{ math.floor(at.x) - (gathers - 1.0), math.floor(at.y) - (gathers - 1.0) };
    let count := convert.truncate(u32, gathers);
    // The maps lie side by side in one texture.
    let atlas: f32x2 = .{ 1.0 / convert.exact(f32, shading.cascade_count), 1.0 };
    let last := 1.0 / texel - 1.0;
    let mut visible: f32 = 0.0;
    let mut total: f32 = 0.0;
    for row in 0 .. count {
        for column in 0 .. count {
            let low := first + f32x2.{ convert.exact(f32, column * 2), convert.exact(f32, row * 2) };
            // The corner four texels share, held inside this cascade's map.
            let corner := math.clamp(low + 1.0, f32x2.{ 1, 1 } ..= f32x2.{ last, last });
            let uv := (corner * texel + f32x2.{ convert.exact(f32, cascade), 0 }) * atlas;
            let occluders := shadow_map.gather(uv);
            let near := saturate(1.0 - math.abs(low - at) / reach);
            let far := saturate(1.0 - math.abs(low + 1.0 - at) / reach);
            // A gather gives the texels from the lower left on, counterclockwise.
            let weights: f32x4 = .{ near.x * far.y, far.x * far.y, far.x * near.y, near.x * near.y };
            for lane in 0 .. 4 {
                visible += if occluders[lane] >= depth { weights[lane] } else { 0.0 };
                total += weights[lane];
            }
        }
    }
    return visible / math.max(total, 1e-6);
};

/// How much of the sun reaches a point past what stands in its way, 0 to 1. Fragment shaders only: it asks how large the
/// pixel is.
pub const shadow := fn(shading: *Shading, shadow_map: gpu.Texture2D(f32), position: f32x3, normal: f32x3) -> f32 {
    if shading.shadow_strength <= 0.0 {
        return 1.0;
    }
    let pixel: Footprint = .{ across = gpu.ddx(position), down = gpu.ddy(position) };
    let placed := cascade_for(shading, position, pixel);
    if placed.cascade >= shading.cascade_count {
        return 1.0;
    }
    let facing := math.dot(normal, shading.sun_direction);
    let slope := 1.0 - saturate(facing);
    let mut visible := cascade_visibility(shading, shadow_map, placed.cascade, position, normal, slope, pixel);
    // A place changes cascade as the camera moves, and two maps of it differ, so the change is a fade. The last one
    // fades to lit. The fade is over where the cascade is given up. The C engine ends it at the map's side, which no
    // point reaches, so its shadows step there: by a quarter of their depth in maps of 256 texels.
    let outward := math.max(math.abs(placed.projected.x), math.abs(placed.projected.y));
    let edge := cascade_edge(shading);
    let share := smoothstep(edge - CASCADE_FADE, edge, outward);
    if share > 0.0 {
        let next := if placed.cascade + 1 < shading.cascade_count {
            cascade_visibility(shading, shadow_map, placed.cascade + 1, position, normal, slope, pixel)
        } else {
            1.0
        };
        visible = math.lerp(visible, next, share);
    }
    visible = smoothstep(0.0, 1.0, visible);
    // A round body compares against its own depth where it turns from the sun, which left blotches. The band narrows
    // under a low sun, so level ground still takes a sunset's shadows.
    let terminator := math.clamp(shading.sun_direction.y * 0.5, 1e-3 ..= TERMINATOR);
    return math.lerp(1.0, visible, smoothstep(terminator / 6.0, terminator, facing));
};

/// How much of the sun the clouds let through, 0 to 1.
pub const cloud_light := fn(shading: *Shading, position: f32x3) -> f32 {
    if shading.cloud_shadow <= 0.0 {
        return 1.0;
    }
    // Where the ray to the sun meets the clouds' plane. A sun on the horizon would meet it nowhere.
    let rise := (shading.cloud_height - position.y) / math.max(shading.sun_direction.y, 0.2);
    let under := position.xz + shading.sun_direction.xz * rise;
    let at := under * (shading.cloud_scale / shading.cloud_height) + shading.cloud_offset;
    return 1.0 - cloud_body(at, shading.cloud_coverage, shading.cloud_softness * 2.0) * shading.cloud_shadow;
};

// THE GROUND

/// Wetness, standing water and snow, 0 to 1.
const Lying := struct {
    wet: f32;
    puddle: f32;
    snow: f32;
};

const ground_cell := fn(ground: Slice(*GroundCell), column: f32, row: f32) -> GroundCell {
    let last := convert.exact(f32, ground_field.CELLS - 1);
    let x := convert.truncate(u32, math.clamp(column, 0.0 ..= last));
    let z := convert.truncate(u32, math.clamp(row, 0.0 ..= last));
    return ground[z * ground_field.CELLS + x];
};

/// Blended from the four nearest columns open to the sky at this height. A point under a roof stays dry in its column's
/// middle and takes its neighbours' weather toward the edge; one in the open loses none to a wall beside it.
const lying_at := fn(shading: *Shading, ground: Slice(*GroundCell), position: f32x3) -> Lying {
    let nothing: Lying = .{ wet = 0.0, puddle = 0.0, snow = 0.0 };
    if shading.ground_is_known == 0 {
        return nothing;
    }
    let at := (position.xz - shading.ground_origin) * shading.ground_cells_per_unit;
    let side := convert.exact(f32, ground_field.CELLS);
    if at.x < 0.0 or at.y < 0.0 or at.x >= side or at.y >= side {
        return nothing;
    }
    let height := position.y + ground_field.COVER_SLACK;
    let is_open := ground_cell(ground, at.x, at.y).cover <= height;
    let column := math.floor(at.x - 0.5);
    let row := math.floor(at.y - 0.5);
    let share: f32x2 = .{ at.x - 0.5 - column, at.y - 0.5 - row };
    let mut held: f32x3 = .{ 0, 0, 0 };
    let mut open: f32 = 0.0;
    for corner in u32.(0) .. 4 {
        let across := corner & 1;
        let along := corner >> 1;
        let cell := ground_cell(ground, column + convert.exact(f32, across), row + convert.exact(f32, along));
        if cell.cover > height {
            continue;
        }
        let weight := (if across == 1 { share.x } else { 1.0 - share.x }) * (if along == 1 { share.y } else { 1.0 - share.y });
        held += gpu.ubyte4_norm_unpack(cell.lying).xyz * weight;
        open += weight;
    }
    if open <= 0.0 {
        return nothing;
    }
    let lying := held / open * (if is_open { 1.0 } else { saturate(open * 2.0) });
    return .{ wet = lying.x, puddle = lying.y, snow = lying.z };
};

/// A surface as light meets it.
pub const Base := struct {
    color: f32x3;
    normal: f32x3;
    /// How strong its highlight is.
    gloss: f32;
};

/// What the weather made of a surface: soaked, a deeper shade of its own colour; standing water, the sky's colour in soft
/// level shapes; snow, a cap on whatever faces up.
pub const weathered := fn(shading: *Shading, ground: Slice(*GroundCell), base: Base, position: f32x3) -> Base {
    let lying := lying_at(shading, ground, position);
    if lying.wet <= 0.0 and lying.snow <= 0.0 {
        return base;
    }
    let mut color := base.color;
    let mut normal := base.normal;
    let up := base.normal.y;
    // The relief the grid is too coarse to hold gives the shapes their edges.
    let grain := noise(position.xz * 1.9) * 0.6 + noise(position.xz * 5.3 + 11.0) * 0.4;
    // Rain runs off a wall, and never reaches an underside.
    let wet := lying.wet * (0.35 * saturate(1.0 + up * 2.0) + 0.65 * saturate(up));
    color *= 1.0 - shading.wet_darkening * wet;
    let mut gloss := math.max(base.gloss, wet * 0.6);
    let pool := smoothstep(0.0, 0.12, lying.puddle - grain * 0.55) * smoothstep(0.75, 0.95, up);
    if pool > 0.0 {
        let view := math.normalize(shading.eye - position);
        let slant := 1.0 - saturate(view.y);
        let grazing := slant * slant * slant;
        let horizon := if shading.fog_density > 0.0 { shading.fog_color } else { shading.sky };
        let mirror := math.lerp(shading.sky, horizon, grazing) * 0.85;
        color = math.lerp(color, mirror, pool * shading.puddle_sky * (0.55 + 0.45 * grazing));
        normal = math.normalize(math.lerp(normal, f32x3.{ 0, 1, 0 }, pool));
        gloss = math.max(gloss, pool);
    }
    // Thin on the relief's high ground first, closed once it lies deep.
    let cap := smoothstep(0.0, 0.25, lying.snow * 1.35 - grain * 0.35) * smoothstep(0.35, 0.7, normal.y);
    return .{ color = math.lerp(color, shading.snow, cap), normal, gloss = gloss * (1.0 - cap) };
};

// ALL OF IT

/// A lamp's own size as a share of its range: inside it the pool stops growing brighter, or it bleaches to white.
const LAMP_SOURCE: f32 = 0.15;
/// How far past a lamp's terminator a face fades to dark, as a cosine.
const LAMP_TERMINATOR: f32 = 0.2;

const lamp_light := fn(shading: *Shading, lamp: *Lamp, base: *Base, position: f32x3) -> f32x3 {
    let toward := lamp.position - position;
    let distance := math.length(toward);
    // Inverse square in the middle and exactly 0 at the range, or every lamp would touch everything.
    let share := saturate(distance / lamp.range);
    let window := 1.0 - share * share * share * share;
    let source := lamp.range * LAMP_SOURCE;
    let strength := window * window / (distance * distance + source * source);
    let direction := toward / math.max(distance, 1e-4);
    // A lamp casts no shadow, so its light ends soon past the terminator, or it would light a wall's far side.
    let facing := saturate(1.0 + math.dot(base.normal, direction) / LAMP_TERMINATOR);
    let lit := banded(base.normal, direction, shading.softness) * facing;
    return base.color * lamp.color * (lamp.intensity * lit * strength);
};

const lamp_cell := fn(shading: *Shading, position: f32x3) -> u32 {
    let last := convert.exact(f32, CELLS - 1);
    let at := (position.xz - shading.lamp_origin) * shading.lamp_cells_per_unit;
    let column := convert.truncate(u32, math.clamp(at.x, 0.0 ..= last));
    let row := convert.truncate(u32, math.clamp(at.y, 0.0 ..= last));
    return row * CELLS + column;
};

const cube := fn(value: f32) -> f32 {
    return value * value * value;
};

/// The light leaving a surface, before fog and the shoulder. `sunlight` is what `shadow` gave.
pub const shade := fn(
    shading: *Shading,
    cells: Slice(*Cell),
    lamps: Slice(*Lamp),
    base: Base,
    position: f32x3,
    sunlight: f32,
) -> f32x3 {
    let view := math.normalize(shading.eye - position);
    let clouds := cloud_light(shading, position);
    let lit := banded(base.normal, shading.sun_direction, shading.softness);
    let ambient := math.lerp(shading.bounce, shading.sky, base.normal.y * 0.5 + 0.5) * shading.ambient;
    let sun := shading.sun_color * ((1.0 - shading.ambient) * lit * shading.intensity);
    // Shadow takes the ambient too: it stands for the sky's light, which a wall also blocks, and the sun's part alone is
    // a faint smudge. The tint is doubled away on the lit bands, so it gathers in the shade.
    let tint := math.lerp(shading.shade_tint, f32x3.{ 1, 1, 1 }, saturate(lit * sunlight * clouds * 2.0));
    let let_through := math.lerp(1.0 - shading.shadow_strength, 1.0, sunlight) * clouds;
    let mut color := base.color * (ambient + sun) * tint * let_through;

    if shading.lamp_count > 0 {
        let cell := &cells[lamp_cell(shading, position)];
        for slot in 0 .. math.min(cell.count, CELL_LIGHTS) {
            color += lamp_light(shading, &lamps[cell.lamp(slot)], &base, position);
        }
    }

    // One highlight, cut to a shape. A soft physical one reads as a smudge, and four lamps' on a curve as a fault.
    let half := math.normalize(view + shading.sun_direction);
    let shine := math.pow(saturate(math.dot(base.normal, half)), 48.0);
    color += shading.sun_color * (crisp(0.3, shine) * base.gloss * 0.35 * sunlight * clouds);
    let silhouette := cube(1.0 - saturate(math.dot(base.normal, view)));
    color += shading.sun_color * (crisp(0.7, silhouette) * shading.rim * 0.25);
    // How fast the normal turns over a pixel. Darkened before the glow, which no edge holds back.
    color *= 1.0 - smoothstep(0.2, 0.9, math.length(gpu.fwidth(base.normal))) * shading.edge;
    return color + base.color * shading.glow;
};

/// Below it colours stay as they were drawn.
const KNEE: f32 = 0.6;

const shoulder_lane := fn(value: f32) -> f32 {
    if value <= KNEE {
        return math.max(value, 0.0);
    }
    let room := 1.0 - KNEE;
    return KNEE + room * (1.0 - math.exp(-(value - KNEE) / room));
};

/// Bends what is brighter than the knee toward 1 and never reaches it, so a lamp and a pale floor stay apart and the
/// bloom can tell them.
pub const shoulder := fn(color: f32x3) -> f32x3 {
    return .{ shoulder_lane(color.x), shoulder_lane(color.y), shoulder_lane(color.z) };
};

/// How much air of a falloff lies under a height. Below the base the density stays what it is there.
const fog_column := fn(height: f32, falloff: f32) -> f32 {
    return if height < 0.0 or falloff * height <= 1e-4 { height } else { (1.0 - math.exp(
        -falloff * height,
    )) / falloff };
};

/// `from` and `to` are heights over the fog's base.
pub const fog_optical := fn(density: f32, distance: f32, from: f32, to: f32, falloff: f32) -> f32 {
    let rise := to - from;
    let mean := if math.abs(rise) > 1e-3 {
        (fog_column(to, falloff) - fog_column(from, falloff)) / rise
    } else {
        math.exp(-falloff * math.max(from, 0.0))
    };
    return density * distance * mean;
};

pub const fogged := fn(shading: *Shading, color: f32x3, position: f32x3) -> f32x3 {
    if shading.fog_density <= 0.0 {
        return color;
    }
    let away := position - shading.eye;
    let distance := math.length(away);
    let from := shading.eye.y - shading.fog_base;
    let optical := fog_optical(shading.fog_density, distance, from, position.y - shading.fog_base, shading.fog_falloff);
    let into_sun := saturate(math.dot(away / math.max(distance, 1e-6), shading.sun_direction));
    let tint := math.lerp(shading.fog_color, shading.sun_color, shading.fog_sun * into_sun * into_sun);
    let mut seen := color;
    if shading.fog_aerial > 0.0 {
        let hue := tint * (brightness(color) / math.max(brightness(tint), 1e-3));
        seen = math.lerp(color, hue, 1.0 - math.exp(-optical * shading.fog_aerial));
    }
    return math.lerp(seen, tint, saturate(1.0 - math.exp(-optical)));
};

/// What a fragment shader returns for light that left a surface, its colour with the alpha multiplied in, as everything
/// `engine/gpu` blends.
pub const surface := fn(shading: *Shading, light: f32x3, alpha: f32, normal: f32x3, position: f32x3) -> Surface {
    return .{
        color = .{ fogged(shading, shoulder(light), position) * alpha, alpha },
        normal_and_distance = .{ normal, math.length(shading.eye - position) },
    };
};
