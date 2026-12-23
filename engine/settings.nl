//! What the person chose, the same in every program: volumes, graphics, what helps them see, hear and follow, their
//! bindings, their name and the layouts of tools. A module asks for what concerns it, `settings.graphics().bloom`, and a
//! settings screen writes it back whole, `settings.graphics_set(chosen)`.
//!
//! `load` is the program's call, at its start, and `save` when a screen closes. The file is `settings.ns` in the save
//! directory, text a person may open. What it says out of range is brought into it and named in the log. A line that does
//! not read loses only itself: the log names its place, what was expected and what holds instead. The file as the person
//! wrote it then lies beside as `settings.refused.ns`, as does one that cannot be read at all, so nothing is lost.
scope settings;

const app := scope "engine/app";
const convert := scope "std/convert";
const input := scope "engine/input";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const saves := scope "engine/save";
const serde := scope "std/serde";
const text := scope "std/text";
const tween := scope "engine/tween";
const validate := scope "std/validate";

const FILE := "settings.ns";
const FILE_REFUSED := "settings.refused.ns";

pub const NAME_BYTES_MAX: u64 = 31;
pub const LAYOUTS_MAX: u64 = 8;
pub const LAYOUT_BYTES_MAX: u64 = 1023;
/// How much of its brightness the whole screen changes a second at most under `flash_reduction`.
pub const FLASH_RATE_MAX: f32 = 1.0;

pub const Channel := enum u8 { master; sound; music; voice; ui; };

/// Each 0 to 1. Everything but the master is a share of it.
pub const Volumes := struct {
    /// Quiet, since a first start at full loudness hurts in headphones.
    #validate.Field.{ minimum = 0.0, maximum = 1.0 }
    master: f32 = 0.4;
    #validate.Field.{ minimum = 0.0, maximum = 1.0 }
    sound: f32 = 1.0;
    #validate.Field.{ minimum = 0.0, maximum = 1.0 }
    music: f32 = 1.0;
    #validate.Field.{ minimum = 0.0, maximum = 1.0 }
    voice: f32 = 1.0;
    #validate.Field.{ minimum = 0.0, maximum = 1.0 }
    ui: f32 = 1.0;
};

pub const Quality := enum u8 {
    off;
    low;
    /// What the program set up.
    medium;
    high;
};

/// A switch turns a thing off; how it looks when it is on is the program's.
pub const Graphics := struct {
    /// A pixel, 1, 2, 4 or 8.
    samples: u32 = 4;
    /// Smooths the edges of the finished picture.
    edge_smoothing: b8 = true;
    ambient_occlusion: b8 = true;
    bloom: b8 = true;
    depth_of_field: b8 = true;
    eye_adaptation: b8 = true;
    light_shafts: b8 = true;
    reflections: b8 = false;
    motion_blur: b8 = false;
    volumetric_fog: b8 = false;
    clouds: b8 = true;
    shadows: Quality = .medium;
    /// From top to bottom in degrees, for a camera that says none.
    #validate.Field.{ minimum = 30.0, maximum = 120.0 }
    field_of_view: f32 = 60.0;
    /// Of the window's resolution, for the 3D scene.
    #validate.Field.{ minimum = 0.25, maximum = 1.0 }
    render_scale: f32 = 1.0;
};

/// The colours a person does not tell apart, which the picture is corrected for.
pub const ColorVision := enum u8 {
    full;
    /// Red and green, reds dark.
    protanopia;
    /// Red and green, the most common.
    deuteranopia;
    /// Blue and green, yellow and violet.
    tritanopia;
};

pub const TextFace := enum u8 {
    /// The program's own.
    program;
    /// Plain open letters.
    plain;
    /// Every letter its own width and shape, so that `b d p q` and `I l 1` stay apart.
    monospace;
};

pub const Accessibility := struct {
    color_vision: ColorVision = .full;
    /// Nothing moves for its looks: `tween.to` lands at once, wipes fade, cameras do not shake.
    reduced_motion: b8 = false;
    /// The whole screen changes its brightness by `FLASH_RATE_MAX` a second at most.
    flash_reduction: b8 = false;
    /// Words for sounds.
    captions: b8 = false;
    /// Words for speech.
    subtitles: b8 = true;
    /// Both ears hear both sides.
    mono_audio: b8 = false;
    #validate.Field.{ minimum = 0.25, maximum = 2.0 }
    game_speed: f32 = 1.0;
    text_face: TextFace = .program;
    /// Pixels between letters at interface scale 1, beyond what the style has.
    #validate.Field.{ minimum = 0.0, maximum = 4.0 }
    letter_spacing: f32 = 0.0;
    /// Every text at a contrast of 7 to 1 or more.
    high_contrast: b8 = false;
    /// Tutorials as the game is played.
    hints: b8 = true;
};

/// The panes of a tool as text only the tool reads.
const Layout := struct {
    name: text.Fixed(NAME_BYTES_MAX) = .{};
    content: text.Fixed(LAYOUT_BYTES_MAX) = .{};
};

/// `context.settings`: what holds now.
#context.Field.{ name = "settings" }
pub const Settings := struct {
    volumes: Volumes = .{};
    graphics: Graphics = .{};
    accessibility: Accessibility = .{};
    player_name: text.Fixed(NAME_BYTES_MAX) = .{};
    layouts: Layout[];
};

/// `context.settings_file`: how what holds stands to the file. Beside `Settings`, which is only values.
#context.Field.{ name = "settings_file" }
pub const SettingsFile := struct {
    /// How often something here was set to another value.
    changes: u64 = 0;
    /// That number, and `input.action_changes()`, when the file and what holds last agreed.
    changes_kept: u64 = 0;
    actions_kept: u64 = 0;
    /// Whether what holds was ever read from the file or written to it.
    is_filed: b8 = false;
    object: live.Object = .{};
};

const SETTINGS_UNSAVED: u64 = 0;
const SETTINGS_READ: u64 = 1;
const SETTINGS_READ_AT: u64 = 2;
const SETTINGS_WRITTEN: u64 = 3;
const SETTINGS_WRITTEN_AT: u64 = 4;
const SETTINGS_LAYOUTS: u64 = 5;
const SETTINGS_FAULTS: u64 = 6;
const SETTINGS: live.Kind = .{
    name = "settings",
    numbers = .{
        .{ name = "changes unsaved" },
        .{ name = "read" },
        // By the program's own clock, `context.clock.elapsed()`.
        .{ name = "last read at", unit = .nanoseconds },
        .{ name = "written" },
        .{ name = "last written at", unit = .nanoseconds },
        .{ name = "layouts", bound = .refuses },
        .{ name = "parts the file had wrong" },
    },
    states = .{ "as shipped", "as in the file", "changed and unsaved" },
};
const SETTINGS_SHIPPED: u64 = 0;
const SETTINGS_FILED: u64 = 1;
const SETTINGS_CHANGED: u64 = 2;

// Before the phase in which a program loads its settings.
#app.System.{ phase = .device_open }
const listing_open := fn() {
    let filed := &mut context.settings_file;
    // A rerun of `main` finds it open.
    if filed.object == live.Object.{} {
        filed.object = context.live.open(&SETTINGS, "settings", meta.caller());
        context.live.capacity_set(filed.object, SETTINGS_LAYOUTS, LAYOUTS_MAX);
        // The bindings the program ships are set by now and are no choice of the person's.
        filed.actions_kept = input.action_changes();
    }
};

#app.System.{ phase = .frame_end }
const listing_show := fn() {
    let filed := &context.settings_file;
    let unsaved := changes_unsaved();
    context.live.set(filed.object, SETTINGS_UNSAVED, unsaved);
    context.live.set(filed.object, SETTINGS_LAYOUTS, context.settings.layouts.items.count);
    context.live.state_set(
        filed.object,
        if unsaved > 0 { SETTINGS_CHANGED } else if filed.is_filed { SETTINGS_FILED } else { SETTINGS_SHIPPED },
    );
};

// After the phase in which a program saves them.
#app.System.{ phase = .device_close }
const listing_close := fn() {
    let unsaved := changes_unsaved();
    if unsaved > 0 {
        log.warn("the program ends with settings that are not saved", .{ changes = unsaved });
    }
    context.live.close(context.settings_file.object);
    context.settings_file.object = .{};
};

/// How often a setting, a binding or a layout was set since the file was last read or written, 0 for nothing to save.
pub const changes_unsaved := fn() -> u64 {
    let filed := &context.settings_file;
    return (filed.changes - filed.changes_kept) + (input.action_changes() - filed.actions_kept);
};

const changed := fn() {
    context.settings_file.changes += 1;
};

/// What holds and the file agree from here on.
const filed_now := fn(times: u64, at: u64) {
    let filed := &mut context.settings_file;
    filed.changes_kept = filed.changes;
    filed.actions_kept = input.action_changes();
    filed.is_filed = true;
    context.live.add(filed.object, times);
    context.live.set(filed.object, at, convert.saturate(u64, context.clock.elapsed().count));
};

/// The file. A field added here or in what it holds has a default and `#serde.Since` with the next version, so that a file
/// without it is only older.
#serde.Document.{ version = 1 }
const Document := struct {
    volumes: Volumes = .{};
    graphics: Graphics = .{};
    accessibility: Accessibility = .{};
    player_name: String = "";
    /// Only those the person changed, by name, for a number means another action in the next build.
    actions: Slice(*ActionText) = .{};
    layouts: Slice(*LayoutText) = .{};
};

const ActionText := struct { name: String; bindings: Slice(*input.Binding); access: input.Access; };
const LayoutText := struct { name: String; content: String; };

pub const volumes := fn() -> Volumes {
    return context.settings.volumes;
};

pub const volumes_set := fn(new: Volumes) {
    let mut kept := new;
    ranges_hold("volumes", &mut kept);
    if kept != context.settings.volumes {
        context.settings.volumes = kept;
        changed();
    }
};

pub const Volumes.of := fn(levels: *mut Volumes, channel: Channel) -> *mut f32 {
    return switch channel {
        case .master { &mut levels.master }
        case .sound { &mut levels.sound }
        case .music { &mut levels.music }
        case .voice { &mut levels.voice }
        case .ui { &mut levels.ui }
    };
};

pub const volume_set := fn(channel: Channel, level: f32) {
    let mut levels := volumes();
    *levels.of(channel) = level;
    volumes_set(levels);
};

/// What the channel plays at: its share of the master, the master itself for `.master`.
pub const volume_effective := fn(channel: Channel) -> f32 {
    let mut levels := volumes();
    let level := *levels.of(channel);
    return if channel == .master { level } else { level * levels.master };
};

pub const graphics := fn() -> Graphics {
    return context.settings.graphics;
};

pub const graphics_set := fn(new: Graphics) {
    let mut kept := new;
    ranges_hold("graphics", &mut kept);
    // The largest there is at or below the one asked for.
    kept.samples = if new.samples >= 8 { 8 } else if new.samples >= 4 { 4 } else if new.samples >= 2 { 2 } else { 1 };
    if kept.samples != new.samples {
        log.warn(
            "a setting is out of range",
            .{ setting = "graphics.samples", found = new.samples, expected = "1, 2, 4 or 8", used = kept.samples },
        );
    }
    if kept != context.settings.graphics {
        context.settings.graphics = kept;
        changed();
    }
};

pub const accessibility := fn() -> Accessibility {
    return context.settings.accessibility;
};

pub const accessibility_set := fn(new: Accessibility) {
    let mut kept := new;
    ranges_hold("accessibility", &mut kept);
    let before := context.settings.accessibility;
    if kept != before {
        context.settings.accessibility = kept;
        changed();
    }
    tween.motion_set(
        .{
            scale = if kept.reduced_motion { 0.0 } else { 1.0 },
            flash_rate_max = if kept.flash_reduction { .some(FLASH_RATE_MAX) } else { .none },
        },
    );
    // Only a change, for the game's own slow motion is none of this.
    if kept.game_speed != before.game_speed {
        app.game_scale_set(kept.game_speed);
    }
};

/// 0 under reduced motion and 1 otherwise: what moves for its looks is multiplied by it, what the game needs is not.
pub const motion_scale := fn() -> f32 {
    return if context.settings.accessibility.reduced_motion { 0.0 } else { 1.0 };
};

/// Brings every number into the range its field states, and says so, for a setting that quietly becomes another looks
/// ignored.
const ranges_hold := fn(section: String, values: *mut $T) {
    validate.mend(
        values,
        fn[section](mended) {
            log.warn(
                "a setting is out of range",
                .{
                    setting = f"{section}.{mended.path}",
                    problem = mended.message,
                    found = mended.found,
                    used = mended.used,
                },
            );
        },
    );
};

/// Empty until the person picks one.
pub const player_name := fn() -> String {
    return context.settings.player_name.view();
};

/// A longer one is cut at a character.
pub const player_name_set := fn(name: String) {
    let kept := text.truncate(name, NAME_BYTES_MAX);
    if kept != player_name() {
        context.settings.player_name.set(kept);
        changed();
    }
};

/// `.none` for a name nothing is saved under. The text stands until the layout is saved again.
pub const layout_get := fn(name: String) -> ?String {
    let layout := layout_find(name)?;
    return .some(layout.content.view());
};

const layout_find := fn(name: String) -> ?*mut Layout {
    for layout in context.settings.layouts.items {
        if layout.name.view() == name {
            return .some(layout);
        }
    }
    return .none;
};

pub const LayoutError := union {
    /// Empty, or longer than `NAME_BYTES_MAX` or `LAYOUT_BYTES_MAX`.
    size_refused;
    /// There are `LAYOUTS_MAX` others.
    full;
    out_of_memory;
};

/// Over the one of that name.
pub const layout_set := fn(name: String, content: String) -> Result(void, LayoutError) {
    if name.count == 0 or name.count > NAME_BYTES_MAX or content.count == 0 or content.count > LAYOUT_BYTES_MAX {
        return .error(.size_refused);
    }
    if let .some(layout) := layout_find(name) {
        if layout.content.view() != content {
            layout.content.set(content);
            changed();
        }
        return;
    }
    let layouts := &mut context.settings.layouts;
    if layouts.items.count >= LAYOUTS_MAX {
        return .error(.full);
    }
    let mut layout: Layout = .{};
    layout.name.set(name);
    layout.content.set(content);
    _ = layouts.push(layout)!;
    changed();
};

/// Everything back to what the program ships, bindings too.
pub const reset := fn() {
    volumes_set(.{});
    graphics_set(.{});
    accessibility_set(.{});
    player_name_set("");
    if context.settings.layouts.items.count > 0 {
        context.settings.layouts.clear();
        changed();
    }
    for row in input.actions() {
        input.bindings_reset(row.id);
    }
};

// The file.

pub const Loaded := enum u8 {
    read;
    /// Some of it did not read and kept the value it had. The whole file lies beside as `settings.refused.ns`, and what
    /// holds counts as unsaved.
    mended;
    /// There is none, as on a first run.
    missing;
    /// It cannot be read, and lies beside as `settings.refused.ns`.
    refused;
};

/// Whatever it answers, the settings hold: what the file does not say keeps the value it had.
pub const load := fn() -> Result(Loaded, saves.Error) {
    return noted(file_load());
};

/// Notes why the file failed; `engine/save` has logged it.
const noted := fn(result: Result($T, saves.Error)) -> Result(T, saves.Error) {
    if let .error(refusal) := &result {
        context.live.failed(context.settings_file.object, f"{*refusal}");
    }
    return result;
};

const file_load := fn() -> Result(Loaded, saves.Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    // The texts of an error stand until the frame ends.
    defer(.success) memory.scope_end(mark);
    let now := &context.settings;
    // An action or a layout the file does not name is left as it is, so none stands here.
    let held: Document = .{
        volumes = now.volumes,
        graphics = now.graphics,
        accessibility = now.accessibility,
        player_name = player_name(),
    };
    let mended := switch saves.mend(Document, FILE, memory, &held) {
        case .value(mended) { mended }
        case .error(.not_found) { return .missing; }
        case .error(.content(refusal)) {
            context.live.failed(context.settings_file.object, f"{refusal}");
            saves.rename(FILE, FILE_REFUSED)!;
            log.error("the settings cannot be read and are set aside", .{ refusal, kept = FILE_REFUSED });
            return .refused;
        }
        case .error(refusal) { return .error(refusal); }
    };
    let document := &mended.value;
    let faults := mended.faults.count;
    context.live.set(context.settings_file.object, SETTINGS_FAULTS, faults);
    if faults > 0 and saves.copy(FILE, FILE_REFUSED) is .value {
        log.warn("some settings did not read; the file is kept as it was", .{ faults, kept = FILE_REFUSED });
    }
    volumes_set(document.volumes);
    graphics_set(document.graphics);
    accessibility_set(document.accessibility);
    player_name_set(document.player_name);
    for wanted in document.actions {
        let .some(action) := input.action_find(wanted.name) else {
            // An action renamed or gone since the file was written.
            log.warn("a binding is left out: no such action", .{ action = wanted.name });
            continue;
        };
        let kept := math.min(wanted.bindings.count, input.BINDINGS_MAX);
        if kept < wanted.bindings.count {
            log.warn("bindings are left out: too many", .{ action = wanted.name, most = input.BINDINGS_MAX });
        }
        // Cut to what fits.
        _ = input.bindings_set(action, wanted.bindings[..kept]);
        input.access_set(action, wanted.access);
    }
    for layout in document.layouts {
        if let .error(refusal) := layout_set(layout.name, layout.content) {
            log.warn("a layout is left out", .{ layout = layout.name, refusal });
        }
    }
    filed_now(SETTINGS_READ, SETTINGS_READ_AT);
    if faults > 0 {
        changed();
        return .mended;
    }
    return .read;
};

pub const save := fn() -> Result(void, saves.Error) {
    return noted(file_save());
};

const file_save := fn() -> Result(void, saves.Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    // The texts of an error stand until the frame ends.
    defer(.success) memory.scope_end(mark);
    let now := &context.settings;
    let mut actions := ActionText[].create(memory);
    for row in input.actions() {
        if input.action_is_changed(row.id) {
            _ = actions.push(.{ name = row.name, bindings = row.bindings, access = row.access })!;
        }
    }
    let mut layouts := LayoutText[].create(memory);
    for layout in now.layouts.items {
        _ = layouts.push(.{ name = layout.name.view(), content = layout.content.view() })!;
    }
    let document: Document = .{
        volumes = now.volumes,
        graphics = now.graphics,
        accessibility = now.accessibility,
        player_name = player_name(),
        actions = actions.items,
        layouts = layouts.items,
    };
    saves.write(FILE, &document, .{ format = .text })!;
    filed_now(SETTINGS_WRITTEN, SETTINGS_WRITTEN_AT);
};
