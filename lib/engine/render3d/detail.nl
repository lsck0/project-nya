//! Levels of detail: which of a model's meshes stands in for it at a distance.
scope detail;

const math := scope "std/math";

pub const LEVELS_MAX: u32 = 4;

pub const Level := struct(M: type) {
    mesh: M;
    /// World units up to which this level is drawn. The last one's is where the model is no longer drawn at all.
    distance: f32;
};

/// A model's meshes from the finest to the coarsest, each a `MeshHandle` or an `asset.Reference(asset.Mesh)`. A value like
/// any other: keep it beside what it draws.
pub const Detail := struct(M: type) {
    levels: Level(M)[LEVELS_MAX];
    count: u32;
} requires count >= 1 and count <= LEVELS_MAX and is_rising(levels[0 .. count]);

const is_rising := fn(levels: Slice(*Level($M))) -> b8 {
    let mut last: f32 = 0.0;
    for level in levels {
        if level.distance <= last {
            return false;
        }
        last = level.distance;
    }
    return true;
};

/// `.none` past the last level.
pub const Detail.level := fn(detail: *Detail($M), distance: f32) -> ?u32 {
    for level in 0 .. detail.count {
        if distance <= detail.levels[level].distance {
            return .some(level);
        }
    }
    return .none;
};

pub const Detail.select := fn(detail: *Detail($M), eye: f32x3, center: f32x3) -> ?M {
    let .some(level) := detail.level(math.distance(eye, center)) else {
        return .none;
    };
    return .some(detail.levels[level].mesh);
};
