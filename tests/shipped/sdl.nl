//! Prints the version of the SDL this program links, R-403.
scope main;

@c_import(.{ library = "sdl" })
const SDL_GetVersion: fn() -> s32;
@c_import const putchar: fn(character: s32) -> s32;

/// Prints how often `unit` goes into `value` as one digit and returns the rest.
const digit_print := fn(value: s32, unit: s32) -> s32 {
    let mut rest := value;
    let mut digit: s32 = 0;
    while rest >= unit {
        rest = rest - unit;
        digit = digit + 1;
    }
    let printed := putchar(48 + digit);
    return rest;
};

const main := fn() {
    let mut rest := digit_print(SDL_GetVersion(), 1000000);
    rest = digit_print(rest, 100000);
    rest = digit_print(rest, 10000);
    rest = digit_print(rest, 1000);
    rest = digit_print(rest, 100);
    rest = digit_print(rest, 10);
    rest = digit_print(rest, 1);
    let printed := putchar(10);
};
