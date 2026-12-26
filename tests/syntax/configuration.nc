// Every form of a configuration file, `.nc`: R-410. It has no scope line, and it is read by `std/serde` from P8 on.

// A field without a type and with one, and helpers that are no field.
const title := "exposition";
const width: u32 = 1280;
let unit := 8;
let sizes := .{ small = 4, large = 16 };

// Literals, a struct, a list, a tuple, an enum's value, a union's variant, an option, a scalar type's constant.
const is_shown := true;
const initial := 'n';
const scale := 1.5;
const color := 0xFF8800;
const window := .{ width = 1280, height = window_height };
const levels := .{ 1, 2, 3 };
const position := (12.0, -3.25);
const theme: Theme = .dark;
const shape: Shape = .circle(2.5);
const parent: ?u32 = .none;
const limit_highest := u32.maximum;

// Names above and below, paths, an index, a count.
const window_height: u32 = 720;
const padding := sizes.small;
const first_level := levels[0];
const level_count := levels.count;

// Operators, a conversion, a text with holes, a choice.
const margin := unit * 2 + 1 - 4 / 2 % 3;
const offset := -(unit + 1);
const is_wide := window.width > 1000 and window.height <= 720 or not is_shown;
const ratio := f32.(level_count);
const heading := f"{title}, {window.width} by {window.height}";
const contrast := if theme == .dark { 0.9 } else { 0.75 };
