//! A window with a word in its middle, drawn by the engine, which opens the window and runs the loop. Closing the
//! window ends it.
scope main;

const app := scope "engine/app";
const render2d := scope "engine/render2d";
const window := scope "engine/window";

#app.System.{ phase = .draw }
const hello_draw := fn(view: *mut window.Window) {
    render2d.text(view, .{ size = 48.0 }, "hello, world", render2d.size(view) / 2.0, .{ align = .center });
};

const main := fn() -> Result(void, app.Error) {
    return app.run(.{ window = .some(.{ title = "hello from nya" }) });
};
