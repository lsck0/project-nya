//! What `engine/tween/transition` shows, drawn over a window: a fade by alpha, a wipe by area, an iris as rings.
scope cover;

const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const math := scope "std/math";
const shapes := scope "engine/render2d/shapes";
const transition := scope "engine/tween/transition";
const window := scope "engine/window";

const .{ Rect } := scope "std/rect";
const .{ Color } := scope "std/color";

/// Straight pieces around an iris, enough that it reads round across a whole screen.
const SEGMENTS: u32 = 96;
/// Rings its soft edge is drawn in, each less clear than the one inside it.
const FEATHER_STEPS: u32 = 16;

/// Over every layer. Nothing when no transition covers anything.
pub const draw := fn(view: *mut window.Window) {
    let .some(overlay) := transition.overlay() else {
        return;
    };
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let before := canvas.state_set(.{ layer = s32.maximum });
    let size := canvas.size();
    switch overlay.kind {
        case .fade_out, .fade_in: {
            let area: Rect = .{ width = size.x, height = size.y };
            shapes.rectangle(view, area, .{ color = faded(overlay.color, overlay.covered) });
        };
        case .wipe_out, .wipe_in: {
            let area: Rect = .{ width = size.x * overlay.covered, height = size.y };
            shapes.rectangle(view, area, .{ color = overlay.color });
        };
        case .iris: { iris_draw(view, &overlay, size); };
    }
    _ = canvas.state_set(before);
};

const iris_draw := fn(view: *mut window.Window, overlay: *transition.Overlay, size: f32x2) {
    let center := overlay.center.or(size * 0.5);
    let reach: f32x2 = .{ math.max(center.x, size.x - center.x), math.max(center.y, size.y - center.y) };
    // So far out that the straight pieces, and not only their corners, clear the farthest corner of the window.
    let open := math.length(reach) / math.cos(math.pi / convert.round_nearest(f32, SEGMENTS));
    let feather := overlay.feather * size.y;
    let edge := math.lerp(overlay.porthole * size.y, open + feather, overlay.iris_open);
    if feather > 0.0 {
        let steps := convert.round_nearest(f32, FEATHER_STEPS);
        for index in 0 .. FEATHER_STEPS {
            let step := convert.round_nearest(f32, index);
            let inner := edge - feather + feather * step / steps;
            let outer := edge - feather + feather * (step + 1.0) / steps;
            ring_draw(view, center, inner, outer, faded(overlay.color, (step + 1.0) / (steps + 1.0)));
        }
    }
    ring_draw(view, center, edge, open + feather, overlay.color);
};

/// The part of a ring that is there: near the middle a soft edge would begin at less than nothing.
const ring_draw := fn(view: *mut window.Window, center: f32x2, inner: f32, outer: f32, color: Color) {
    let start := math.max(inner, 0.0);
    if outer > start {
        shapes.ring(view, center, start, outer, color, SEGMENTS);
    }
};

const faded := fn(color: Color, share: f32) -> Color {
    let mut fainter := color;
    fainter.alpha *= share;
    return fainter;
};
