//! A window with a line of text, drawn by raylib in a font that is part of the executable. Escape or closing the window
//! ends it.
scope main;

const convert := scope "std/convert";
const file := scope "std/file";
const process := scope "std/process";
const raylib := scope "raylib";

/// Read when the program is compiled, so the executable needs no file beside it. The path starts at this file.
const FONT_BYTES := file.embed("../../assets/fonts/IBMPlexMono.ttf");
const FONT_SIZE: c_int = 48;

/// Text as C takes it: the address of its first byte, with a zero byte behind the last.
const MESSAGE: *u8 = "hello, world";
const BACKGROUND := raylib.Color.{ r = 20, g = 18, b = 31, a = 255 };
const FOREGROUND := raylib.Color.{ r = 255, g = 180, b = 210, a = 255 };

const main := fn() {
    raylib.InitWindow(800, 450, "hello from nya");
    if not raylib.IsWindowReady() {
        // raylib has printed why, and there is nothing to close: `CloseWindow` calls the graphics driver, which raylib
        // loads together with the window.
        process.exit(1);
    }
    defer raylib.CloseWindow();
    raylib.SetTargetFPS(60);

    // The file type tells raylib how to read the bytes. No list of characters means those of ASCII.
    let font := raylib.LoadFontFromMemory(
        ".ttf",
        FONT_BYTES.start,
        convert.exact(c_int, FONT_BYTES.count),
        FONT_SIZE,
        .none,
        0,
    );
    defer raylib.UnloadFont(font);

    while not raylib.WindowShouldClose() limit none {
        frame_draw(font);
    }
};

/// Draws the message in the middle of the window.
const frame_draw := fn(font: raylib.Font) {
    const HEIGHT := c_float.(convert.round_nearest(f32, FONT_SIZE));
    const SPACING: c_float = 0.0;

    raylib.BeginDrawing();
    defer raylib.EndDrawing();
    raylib.ClearBackground(BACKGROUND);

    let size := raylib.MeasureTextEx(font, MESSAGE, HEIGHT, SPACING);
    let width := c_float.(convert.round_nearest(f32, raylib.GetScreenWidth()));
    let height := c_float.(convert.round_nearest(f32, raylib.GetScreenHeight()));
    let place := raylib.Vector2.{ x = (width - size.x) / 2.0, y = (height - size.y) / 2.0 };
    raylib.DrawTextEx(font, MESSAGE, place, HEIGHT, SPACING, FOREGROUND);
};
