//! Opens a window through the shipped binding of SDL, R-403, and asks SDL for its size and for two rectangles'
//! overlap: C numbers, a struct of C's and a type without fields cross in both directions. The test runs it on SDL's
//! offscreen driver.
scope main;

const io := scope "std/io";
const sdl := scope "sdl";

const main := fn() {
    if not sdl.SDL_Init(u32.(sdl.SDL_INIT_VIDEO)) {
        io.println("SDL does not start");
        return;
    }
    defer { sdl.SDL_Quit(); }

    let .some(window) := sdl.SDL_CreateWindow("a window", 320, 200, 0) else {
        io.println("no window opens");
        return;
    };
    defer { sdl.SDL_DestroyWindow(window); }

    let mut width: c_int = 0;
    let mut height: c_int = 0;
    let measured := sdl.SDL_GetWindowSize(window, &mut width, &mut height);
    if measured and width == 320 and height * 2 == 400 {
        io.println("the window is 320 by 200");
    }

    let left := sdl.SDL_Rect.{ x = 0, y = -5, w = 10, h = 10 };
    let right := sdl.SDL_Rect.{ x = 4, y = 0, w = 10, h = 10 };
    let mut shared := sdl.SDL_Rect.{};
    if sdl.SDL_GetRectIntersection(&left, &right, &mut shared) and shared.x == 4 and shared.w == 6 and shared.h == 5 {
        io.println("the rectangles share 6 by 5");
    }
};
