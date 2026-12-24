//! Asks the shipped raylib, R-403, what needs no window: its text functions and its random numbers.
scope main;

@c_import(.{ library = "raylib" }) const SetRandomSeed: fn(seed: u32);
@c_import(.{ library = "raylib" }) const GetRandomValue: fn(min: s32, max: s32) -> s32;
@c_import(.{ library = "raylib" }) const TextToUpper: fn(text: *u8) -> *u8;
@c_import(.{ library = "raylib" }) const TextSubtext: fn(text: *u8, position: s32, length: s32) -> *u8;
@c_import(.{ library = "raylib" }) const GetFileName: fn(path: *u8) -> *u8;
@c_import const puts: fn(text: *u8) -> s32;

const main := fn() {
    let upper := puts(TextToUpper("raylib without a window"));
    let part := puts(TextSubtext("raylib without a window", 7, 7));
    let name := puts(GetFileName("assets/fonts/nya.ttf"));

    SetRandomSeed(1);
    let mut count: s32 = 0;
    let mut in_range: s32 = 0;
    while count < 100 {
        let value := GetRandomValue(-3, 3);
        if value >= -3 and value <= 3 {
            in_range = in_range + 1;
        }
        count = count + 1;
    }
    if in_range == 100 {
        let drawn := puts("every random value is in its range");
    }
};
