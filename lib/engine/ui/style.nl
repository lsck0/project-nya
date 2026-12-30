//! How an interface looks, as one value: `Style`, whose defaults are the dark theme, and `StyleChange`, one field of it
//! set to something else. A variant is a named list of changes laid over the style around it, and a theme is a style
//! with its variants, written out in a `.nc` file the compiler reads at compile time and `Interface.theme_load` again
//! while the program runs.
//!
//! ```nya
//! const DARK := style.theme_embed(file.embed("dark.nc"));
//! interface.variant_set("quiet", .{ .outline(0.0), .button(.{ ... }) });
//! ```
scope style;

const file := scope "std/file";
const math := scope "std/math";
const meta := scope "std/meta";
const serde := scope "std/serde";
const .{ Color, TRANSPARENT, hex } := scope "std/color";
const .{ Rect } := scope "std/rect";


pub const TextRole := enum u8 {
    /// The role of the panel around it.
    inherit;
    body;
    small;
    title;
    mono;
};

/// What a label does with text too wide for its room.
pub const Overflow := enum u8 {
    inherit;
    /// Runs past it.
    visible;
    wrap;
    /// Is drawn smaller.
    shrink;
};

/// What a readout means, for the palette to colour.
pub const Tone := enum u8 {
    accent;
    red;
    orange;
    yellow;
    green;
    cyan;
    blue;
    violet;
    grey;
};

/// The course of an animation from 0 to 1.
pub const Easing := enum u8 {
    linear;
    quadratic_out;
    cubic_out;
    /// Slow at both ends.
    smooth;
    /// Past its end and back.
    back_out;
};

pub const Easing.at := fn(easing: Easing, share: f32) -> f32 {
    let t := math.clamp(share, 0.0 ..= 1.0);
    let rest := 1.0 - t;
    return switch easing {
        case .linear: { t };
        case .quadratic_out: { 1.0 - rest * rest };
        case .cubic_out: { 1.0 - rest * rest * rest };
        case .smooth: { t * t * (3.0 - 2.0 * t) };
        case .back_out: { 1.0 - rest * rest * (2.70158 * rest - 1.70158) };
    };
};

pub const ScaleMode := enum u8 {
    /// By the density of the display alone.
    display;
    /// `Style.reference_height` pixels of window height are scale 1, for a game drawn like a picture.
    window_height;
};

/// A nine-slice cut from a texture in place of a flat shape: corners keep their size, edges and middle stretch.
pub const Skin := struct {
    /// Empty draws the flat shape.
    texture: String = "";
    /// Of the texture, in its pixels, the whole of it at no size.
    source: Rect = .{};
    left: f32 = 0.0;
    right: f32 = 0.0;
    top: f32 = 0.0;
    bottom: f32 = 0.0;
    /// Texture pixels per unit.
    density: f32 = 1.0;
    /// Edges and middle repeat instead of stretching.
    is_tiled: b8 = false;
    /// Its middle is left out.
    is_hollow: b8 = false;
    /// Multiplied in, `.none` for the texture as it is.
    tint: ?Color = .none;
};

pub const StateSkins := struct {
    normal: Skin = .{};
    focused: Skin = .{};
    pressed: Skin = .{};
    disabled: Skin = .{};
};

pub const StateColors := struct {
    normal: Color;
    /// Under the pointer as well, since the pointer focuses what it is over.
    focused: Color;
    pressed: Color;
    disabled: Color;
};

/// Of the code editor, each at least 4.5:1 on the panel, the track and the selection, and 7:1 in high contrast.
pub const SyntaxColors := struct {
    keyword: Color = hex"#C678DD";
    type: Color = hex"#E5C07B";
    constant: Color = hex"#56B6C2";
    number: Color = hex"#D19A66";
    string: Color = hex"#98C379";
    comment: Color = hex"#9DA0AA";
    directive: Color = hex"#E17079";
};

/// By meaning, of a meter, a heat strip or the series of a chart.
pub const Palette := struct {
    red: Color = hex"#EF5878";
    orange: Color = hex"#EF7E41";
    yellow: Color = hex"#E8C630";
    green: Color = hex"#66C985";
    cyan: Color = hex"#4ABFD0";
    blue: Color = hex"#6B9CF4";
    violet: Color = hex"#B288E8";
    grey: Color = hex"#A59C92";
};

/// The asset played at each event, empty for silence.
pub const Sounds := struct {
    hover: String = "";
    press: String = "";
    activate: String = "";
    open: String = "";
    close: String = "";
    type: String = "";
    erase: String = "";
    refuse: String = "";
    submit: String = "";
    /// Between two hovers, so a sweep down a list ticks and does not rattle.
    hover_interval_seconds: f32 = 0.06;
};

/// Sizes are units, pixels at scale 1; colours are red, green, blue and alpha, each 0 to 1.
pub const Style := struct {
    /// Registered font names. Empty is the engine's own face, and for titles the body's.
    font: String = "";
    title_font: String = "";
    mono_font: String = "";
    body_size: f32 = 14.0;
    small_size: f32 = 12.0;
    title_size: f32 = 14.0;
    /// Added after every letter. The person's own setting comes on top.
    letter_spacing: f32 = 0.0;

    /// Multiplies every size.
    scale: f32 = 1.0;
    /// Also by the system's content scale beyond the density of the pixels, which always counts.
    follows_display_scale: b8 = false;
    scale_mode: ScaleMode = .display;
    reference_height: f32 = 1080.0;

    /// Between the safe area and a top level panel.
    margin: f32 = 16.0;
    padding: f32 = 8.0;
    spacing: f32 = 6.0;
    radius: f32 = 2.0;
    outline: f32 = 0.0;
    /// How far the ledge under a body reaches, and so how far a press sinks it.
    depth: f32 = 0.0;
    /// How much a widget grows for a moment when it takes focus.
    pop: f32 = 0.0;
    /// How far it rises while it has focus.
    lift: f32 = 0.0;
    shadow_blur: f32 = 0.0;
    shadow_drop: f32 = 0.0;
    /// Of what lies under a scrim.
    blur: f32 = 0.0;
    focus_bar: f32 = 2.0;
    /// The thickness of a hairline.
    rule: f32 = 1.0;
    /// After every letter of a caption.
    tracking: f32 = 3.0;
    meter_cell: f32 = 12.0;
    meter_gap: f32 = 3.0;
    meter_height: f32 = 10.0;
    heat_height: f32 = 18.0;
    /// Of a button, slider or field; 0 follows the height of the text.
    item_height: f32 = 0.0;
    overflow: Overflow = .visible;

    /// How long focus and press take to fade, 0 for at once.
    transition_seconds: f32 = 0.08;
    /// How long a panel takes to slide in, and from how far below.
    appear_seconds: f32 = 0.15;
    appear_offset: f32 = 12.0;
    /// Between the widgets of a panel that fade in one after another.
    appear_stagger_seconds: f32 = 0.0;
    easing: Easing = .cubic_out;

    /// Behind a modal panel.
    scrim: Color = hex"#01030599";
    panel: Color = hex"#0A1016F5";
    /// Outlines and ledges.
    ink: Color = hex"#020407";
    /// Hairlines.
    line: Color = hex"#B0C5D829";
    shadow: Color = TRANSPARENT;
    /// Light from above: the top of a body leans towards it by its alpha.
    sheen: Color = hex"#FFFFFF00";
    /// The empty part of a slider, a toggle or a field.
    track: Color = hex"#05090D";
    accent: Color = hex"#2BAE9C";
    /// Behind letters that are selected, which stay readable on it.
    selection: Color = hex"#113031";
    text_dim: Color = hex"#94A2B2";
    danger: Color = hex"#F4717E";
    button: StateColors = .{
        normal = hex"#121B23",
        focused = hex"#1A252E",
        pressed = hex"#0D151B",
        disabled = hex"#0F171E",
    };
    text: StateColors = .{
        normal = hex"#E8E3D4",
        focused = hex"#FFFAED",
        pressed = hex"#CCC8BB",
        disabled = hex"#6A7786",
    };
    syntax: SyntaxColors = .{};
    palette: Palette = .{};

    /// Tiled over the ground of the surface, each tile `page_tile` wide, 0 for the texture's own size.
    page: String = "";
    page_tile: f32 = 0.0;
    page_tint: ?Color = .none;
    /// What an icon that names no texture is cut from.
    icon_sheet: String = "";

    panel_skin: Skin = .{};
    button_skin: StateSkins = .{};
    track_skin: Skin = .{};
    knob_skin: Skin = .{};
    separator_skin: Skin = .{};

    text_shadow: Color = TRANSPARENT;
    text_shadow_offset: f32x2 = .{ 0.0, 0.0 };
    text_outline: f32 = 0.0;
    text_outline_color: Color = TRANSPARENT;

    /// How far the sound of a typed letter is pitched at random, up or down.
    type_pitch_semitones: f32 = 0.0;
    sounds: Sounds = .{};
};

/// One field of `Style` with another value: `.outline(1.0)`.
pub const StyleChange := meta.union_make(meta.fields(Style));

pub const Style.change := fn(style: *mut Style, change: *StyleChange) {
    unroll for field in meta.fields(Style) {
        unroll for variant in meta.variants(StyleChange) {
            if variant.name == field.name {
                if let .some(value) := meta.variant_get(change, variant) {
                    meta.field_set(style, field, *value);
                }
            }
        }
    }
};

pub const Style.with := fn(style: *Style, changes: Slice(*StyleChange)) -> Style {
    let mut changed := *style;
    for change in changes {
        changed.change(change);
    }
    return changed;
};

pub const Style.tone := fn(style: *Style, tone: Tone) -> Color {
    return switch tone {
        case .accent: { style.accent };
        case .red: { style.palette.red };
        case .orange: { style.palette.orange };
        case .yellow: { style.palette.yellow };
        case .green: { style.palette.green };
        case .cyan: { style.palette.cyan };
        case .blue: { style.palette.blue };
        case .violet: { style.palette.violet };
        case .grey: { style.palette.grey };
    };
};

/// What is wrong with a style, for a theme somebody edits by hand.
pub const Problem := struct {
    field: String;
    kind: enum u8 { not_positive; negative; channel_out_of_range; };
};

/// The first field no interface can be drawn with. A theme that has one is refused whole and the last one stays.
pub const Style.problem := fn(style: *Style) -> ?Problem {
    unroll for field in meta.fields(Style) {
        let value := meta.field_get(*style, field);
        if field.type == f32 {
            if is_divisor(field.name) and not (value > 0.0) {
                return .some(.{ field = field.name, kind = .not_positive });
            }
            // Written so that a value that is no number fails too.
            if not (value >= 0.0) {
                return .some(.{ field = field.name, kind = .negative });
            }
        } else if field.type == Color {
            if not is_color(value) {
                return .some(.{ field = field.name, kind = .channel_out_of_range });
            }
        } else if field.type == StateColors or field.type == Palette or field.type == SyntaxColors {
            unroll for part in meta.fields(field.type) {
                if not is_color(meta.field_get(value, part)) {
                    return .some(.{ field = field.name, kind = .channel_out_of_range });
                }
            }
        }
    }
    return .none;
};

const is_divisor := fn(name: String) -> b8 {
    for divisor in &.{ "body_size", "small_size", "title_size", "scale", "reference_height" } {
        if *divisor == name {
            return true;
        }
    }
    return false;
};

const is_color := fn(color: Color) -> b8 {
    let channels := color.to_vector();
    for lane in 0 .. 4 {
        if not (channels[lane] >= 0.0 and channels[lane] <= 1.0) {
            return false;
        }
    }
    return true;
};

/// Style changes under a name, laid over whatever style is around them.
pub const Variant := struct {
    name: String;
    changes: Slice(*StyleChange);
};

pub const Theme := struct {
    style: Style;
    variants: Slice(*Variant);
};

/// What small text needs, of WCAG 2.2, and what a theme for high contrast gives it.
pub const CONTRAST_MINIMUM: f32 = 4.5;
pub const CONTRAST_HIGH: f32 = 7.0;
/// Between what is selected and what it lies on, which is an area and no letter.
const SELECTION_CONTRAST: f32 = 1.2;

/// Two colours of a theme that are too close, by the names of their fields.
pub const Faint := struct {
    color: String;
    ground: String;
    /// The variant that has them, empty for the style itself.
    variant: String = "";
    contrast: f32;
};

const Ground := struct {
    name: String;
    color: Color;
};

/// The first pair of colours that breaks what every theme promises: the selection is seen on the panel and on the
/// track, letters and those of code are read at `minimum` on all three, dim ones and those of danger on the panel and the
/// track, and the letters of a button on it, in each state and variant.
pub const Theme.faint := fn(theme: *Theme, minimum: f32) -> ?Faint {
    let style := &theme.style;
    let track := style.track.over(style.panel);
    let selection := style.selection.over(track);
    let grounds: Ground[3] = .{
        .{ name = "panel", color = style.panel },
        .{ name = "track", color = track },
        .{ name = "selection", color = selection },
    };
    let mut found: ?Faint = .none;
    for index in 0 .. grounds.count {
        let ground := &grounds[index];
        if ground.name != "selection" {
            faint_note(&mut found, "selection", selection, ground, SELECTION_CONTRAST);
            faint_note(&mut found, "text_dim", style.text_dim, ground, minimum);
            faint_note(&mut found, "danger", style.danger, ground, minimum);
        }
        faint_note(&mut found, "text", style.text.normal, ground, minimum);
        unroll for field in meta.fields(SyntaxColors) {
            faint_note(&mut found, field.name, meta.field_get(style.syntax, field), ground, minimum);
        }
    }
    buttons_note(&mut found, style, "", minimum);
    for variant in theme.variants {
        let changed := style.with(variant.changes);
        buttons_note(&mut found, &changed, variant.name, minimum);
    }
    return found;
};

const buttons_note := fn(found: *mut ?Faint, style: *Style, variant: String, minimum: f32) {
    unroll for state in meta.fields(StateColors) {
        // One that is disabled may fade, as WCAG has it.
        if state.name != "disabled" {
            let body := meta.field_get(style.button, state).over(style.panel);
            let ground: Ground = .{ name = "button", color = body };
            faint_note(found, "text", meta.field_get(style.text, state), &ground, minimum, variant);
        }
    }
};

const faint_note := fn(
    found: *mut ?Faint,
    name: String,
    color: Color,
    ground: *Ground,
    minimum: f32,
    variant: String = "",
) {
    let contrast := color.over(ground.color).contrast(ground.color);
    if *found is .none and contrast < minimum {
        *found = .some(.{ color = name, ground = ground.name, variant, contrast });
    }
};

/// A theme of the program, read and checked while compiling, so that one no interface can be drawn with does not build,
/// and neither does one whose letters or whose selection cannot be told from their ground.
pub const theme_embed := fn(bytes: Slice(*u8), contrast_minimum: f32 = CONTRAST_MINIMUM) -> Theme {
    let theme := serde.nc_parse(Theme, bytes, meta.arena())!;
    assert theme.style.problem() is .none;
    assert theme.faint(contrast_minimum) is .none;
    return theme;
};

/// The defaults of `Style` and the four variants every program may name: `primary` for the action a screen is for,
/// `danger` for one that cannot be undone, `key` for the cap of a key hint and `flat` for a panel without its skin.
pub const DARK := theme_embed(file.embed("themes/dark.nc"));
pub const LIGHT := theme_embed(file.embed("themes/light.nc"));
/// Every text at least 7:1 on every ground it stands on, and an outline around every widget.
pub const HIGH_CONTRAST := theme_embed(file.embed("themes/high_contrast.nc"), CONTRAST_HIGH);

/// Which of the program's themes suits the person's system and settings.
pub const theme_for := fn(preferences: *Preferences) -> *Theme {
    if preferences.has_high_contrast {
        return &HIGH_CONTRAST;
    }
    return if preferences.is_light { &LIGHT } else { &DARK };
};

/// What the person asked for, of the program or of the system. It wins over any style.
pub const Preferences := struct {
    has_reduced_motion: b8 = false;
    has_high_contrast: b8 = false;
    is_light: b8 = false;
    /// Multiplies the size of everything, text included.
    scale: f32 = 1.0;
    letter_spacing: f32 = 0.0;
    /// The interface is read from right to left.
    is_mirrored: b8 = false;
};
