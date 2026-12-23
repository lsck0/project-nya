//! The faces that come with the engine.
scope faces;

const file := scope "std/file";
const texts := scope "engine/render2d/text";

/// A typeface, whatever its size.
pub const Face := struct {
    index: u32 = 0;
};

pub const Face.(_ == _) := fn(left: *Face, right: *Face) -> b8 {
    return left.index == right.index;
};

/// Inter.
pub const FACE_TEXT: Face = .{ index = 0 };
/// Inter's heavier cut.
pub const FACE_STRONG: Face = .{ index = 1 };
/// IBM Plex Mono.
pub const FACE_MONO: Face = .{ index = 2 };

/// The files behind them, in that order. The names are the C engine's paths, which its frame hashes hold.
pub const BUILT_IN: texts.FaceSource[3] = .{
    .{ name = "./assets/fonts/Inter-Regular.ttf", bytes = file.embed("fonts/Inter-Regular.ttf") },
    .{ name = "./assets/fonts/Inter-SemiBold.ttf", bytes = file.embed("fonts/Inter-SemiBold.ttf") },
    .{ name = "./assets/fonts/IBMPlexMono.ttf", bytes = file.embed("fonts/IBMPlexMono.ttf") },
};
