//! What the person chose, the same in every program: volumes, graphics, what helps them see, hear and follow, their
//! bindings, their name and the layouts of tools. A module asks for what concerns it, `settings.graphics().bloom`, and a
//! settings screen writes it back whole, `settings.graphics_set(chosen)`.
//!
//! `load` is the program's call, at its start, and `save` when a screen closes. The file is `settings.ns` in the save
//! directory, text a person may open. What it says out of range is brought into it and named in the log. A line that does
//! not read loses only itself: the log names its place, what was expected and what holds instead. The file as the person
//! wrote it then lies beside as `settings.refused-<a number of its content>.ns`, as does one that cannot be read at all.
//!
//! No save makes the file poorer. What this build does not know, a setting of a newer one, an action, more bindings or
//! layouts than there is room for, is written back as it was read. What the file was given since by hand or by a second
//! program holds, wherever this one has not changed the same thing, and the file as it stood lies beside too. Of a layout
//! that both have, this program's holds, and an action that the file no longer names stays as it is here.
//!
//! A file of a newer build keeps its version number through a save, so that build converts nothing twice, and lies beside
//! as it was, `settings.version-<its number>.ns`. A known setting whose value this build does not know takes the one that
//! holds here, and the copy alone has the other.
//!
//! In a session that is replayed, `engine/app/session`, `load` reads what was read then, and `save` writes nothing and
//! sends no `.save_written`. What a `save` took over from a file that something else had changed is not in the session.
scope settings;

const app := scope "engine/app";
const arena := scope "std/arena";
const convert := scope "std/convert";
const hash := scope "std/hash";
const input := scope "engine/input";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const saves := scope "engine/save";
const serde := scope "std/serde";
const slice := scope "std/slice";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const tween := scope "engine/tween";
const validate := scope "std/validate";

const FILE := "settings.ns";
/// Of the file, as `Document` describes it.
const VERSION: u32 = 1;

/// The sections a field of a newer build is kept in, "" the document itself.
const SECTIONS: String[_] = .{ "", "volumes", "graphics", "accessibility" };

pub const NAME_BYTES_MAX: u64 = 31;
pub const LAYOUTS_MAX: u64 = 8;
pub const LAYOUT_BYTES_MAX: u64 = 1023;
/// What the file may hold that this build has no place for.
const UNPLACED_BYTES_MAX: u64 = 16777216;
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

/// What is one value each, which the file and the program can both have changed.
const Values := struct {
    volumes: Volumes = .{};
    graphics: Graphics = .{};
    accessibility: Accessibility = .{};
    player_name: text.Fixed(NAME_BYTES_MAX) = .{};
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
    /// What held then, and the number of the file's content.
    values_kept: Values = .{};
    content: ?u64 = .none;
    /// What the file has and this build has no place for, in memory of its own.
    memory: ?arena.Arena = .none;
    actions: Slice(*ActionText) = .{};
    layouts: Slice(*LayoutText) = .{};
    fields: Slice(*FieldText) = .{};
    /// Of the newer build that wrote the file.
    version_newer: ?u32 = .none;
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
    if let .some(memory) := &mut context.settings_file.memory {
        memory.destroy();
    }
    context.settings_file = .{};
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
    filed.values_kept = values_now();
    filed.is_filed = true;
    context.live.add(filed.object, times);
    context.live.set(filed.object, at, convert.saturate(u64, context.clock.elapsed().count));
};

/// The file. A field added here or in what it holds has a default and `#serde.Since` with the next version, so that a file
/// without it is only older.
#serde.Document.{ version = VERSION }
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
/// A field as it stands in the file, name and value.
const FieldText := struct {
    section: String;
    name: String;
    /// Only the newer build knows whether it is a secret.
    #secret
    words: String;
};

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
        case .master: { &mut levels.master };
        case .sound: { &mut levels.sound };
        case .music: { &mut levels.music };
        case .voice: { &mut levels.voice };
        case .ui: { &mut levels.ui };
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

/// `.none` for a name nothing is saved under. The text stands until a layout is set or the settings are reset or loaded.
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
    /// Some of it did not read and kept the value it had. The whole file lies beside, and what holds counts as unsaved.
    mended;
    /// There is none, as on a first run.
    missing;
    /// It cannot be read, and lies beside.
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
    let bytes := switch file_read(memory) {
        case .value(bytes): { bytes };
        case .error(.not_found): { return .missing; };
        case .error(refusal): { return .error(refusal); };
    };
    let found := switch document_read(bytes, memory) {
        case .value(found): { found };
        case .error(.out_of_memory(_)): { return .error(.out_of_memory); };
        case .error(refusal): {
            context.live.failed(context.settings_file.object, f"{refusal}");
            let kept := name_aside(bytes, memory)!;
            if not app.is_replaying() {
                saves.rename(FILE, kept)!;
            }
            log.error("the settings cannot be read and are set aside", .{ refusal, kept });
            return .refused;
        };
    };
    let document := &found.document;
    let mut is_kept_beside := true;
    if found.lost > 0 {
        is_kept_beside = aside_copy(bytes, "some settings did not read", memory) is .value(_);
    }
    if let .some(version) := found.version_newer and newer_copy(bytes, version, memory) is .error(_) {
        is_kept_beside = false;
    }
    values_set(found.values);
    actions_take(document.actions);
    layouts_take(document.layouts);
    unplaced_keep(&found)!;
    filed_now(SETTINGS_READ, SETTINGS_READ_AT);
    // Without a copy the next save tries again to make one, and writes nothing over the file before it has.
    context.settings_file.content = if is_kept_beside { .some(hash.xxh3(bytes)) } else { .none };
    if found.lost > 0 or not is_all_in(document) {
        // The file does not say all that holds.
        changed();
    }
    return if found.lost > 0 { .mended } else { .read };
};

/// What was read then in a session that is replayed, for the person at this machine has other settings.
const file_read := fn(memory: *mut arena.Arena) -> Result(Slice(*u8), saves.Error) {
    if app.is_replaying() {
        let words := app.text_played(FILE).or_error(.not_found)!;
        return .value(words.bytes());
    }
    let read := saves.read_bytes(FILE, memory);
    if app.is_recording() {
        app.text_keep(
            FILE,
            if let .value(bytes) := read { .some(text.from_utf8_lossy(memory, bytes)!) } else { .none },
        );
    }
    return read;
};

const Found := struct {
    document: Document;
    values: Values;
    /// What this build does not know and can write back.
    fields: Slice(*FieldText);
    /// How many parts did not read and stand in none of them.
    lost: u64;
    version_newer: ?u32;
};

/// What it does not say has the value that holds.
const document_read := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(Found, serde.Error) {
    let now := &context.settings;
    // An action or a layout the file does not name is left as it is, so none stands here.
    let held: Document = .{
        volumes = now.volumes,
        graphics = now.graphics,
        accessibility = now.accessibility,
        player_name = player_name(),
    };
    let mended := serde.mend(Document, bytes, memory, FILE, .some(&held))!;
    let mut fields := FieldText[].create(memory);
    let mut lost: u64 = 0;
    let mut version_newer: ?u32 = .none;
    for fault in mended.faults {
        if let .version_differs(failure) := fault.error {
            // Also where the first line is damaged behind the version.
            version_newer = if let .value(version) := u32.parse(failure.found) { .some(version) } else { .none };
            log.info("the settings are of a newer build", .{ path = FILE, refusal = fault.error });
        } else if let .some(field) := field_of(fault) {
            // The newer build refuses a name that stands twice.
            let is_repeated := fields.items
                |> iter.any(fn[field](one) one.section == field.section and one.name == field.name);
            log.info("a setting of another build", .{ section = field.section, name = field.name, is_repeated });
            if is_repeated {
                lost += 1;
            } else {
                _ = fields.push(field).or_error(.out_of_memory(.{}))!;
            }
        } else {
            log.warn(
                "a part of the settings is not as written",
                .{ path = FILE, refusal = fault.error, used = fault.used },
            );
            lost += 1;
        }
    }
    let document := &mended.value;
    let mut values: Values = .{
        volumes = document.volumes,
        graphics = document.graphics,
        accessibility = document.accessibility,
    };
    values.player_name.set(text.truncate(document.player_name, NAME_BYTES_MAX));
    if values.player_name.view() != document.player_name {
        log.warn("the name is cut", .{ bytes = document.player_name.count, most = NAME_BYTES_MAX });
        lost += 1;
    }
    context.live.set(context.settings_file.object, SETTINGS_FAULTS, lost);
    return .value(.{ document = *document, values, fields = fields.items, lost, version_newer });
};

/// A field this build does not know, `.none` for any other fault and for one deeper down, inside an action
/// or a layout.
const field_of := fn(fault: *serde.Fault) -> ?FieldText {
    let .unknown_field(failure) := fault.error else {
        return .none;
    };
    // From a JSON document it has a quote in front, and `.ns` has no such field.
    if fault.unread.count == 0 or text.starts_with(fault.unread, "\"") {
        return .none;
    }
    for section in SECTIONS {
        let way := if section.count == 0 { failure.name } else { f"{*section}.{failure.name}" };
        if failure.path == way {
            return .some(.{ section = *section, name = failure.name, words = fault.unread });
        }
    }
    return .none;
};

const values_now := fn() -> Values {
    let now := &context.settings;
    return .{
        volumes = now.volumes,
        graphics = now.graphics,
        accessibility = now.accessibility,
        player_name = now.player_name,
    };
};

const values_set := fn(values: Values) {
    volumes_set(values.volumes);
    graphics_set(values.graphics);
    accessibility_set(values.accessibility);
    player_name_set(values.player_name.view());
};

const actions_take := fn(wanted_actions: Slice(*ActionText)) {
    for wanted in wanted_actions {
        let .some(action) := input.action_find(wanted.name) else {
            // Of another build.
            log.warn("a binding rests in the file: no such action", .{ action = wanted.name });
            continue;
        };
        let kept := math.min(wanted.bindings.count, input.BINDINGS_MAX);
        if kept < wanted.bindings.count {
            log.warn("bindings rest in the file: too many", .{ action = wanted.name, most = input.BINDINGS_MAX });
        }
        // Cut to what fits.
        _ = input.bindings_set(action, wanted.bindings[..kept]);
        input.access_set(action, wanted.access);
    }
};

const layouts_take := fn(wanted_layouts: Slice(*LayoutText)) {
    for layout in wanted_layouts {
        if let .error(refusal) := layout_set(layout.name, layout.content) {
            log.warn("a layout rests in the file", .{ layout = layout.name, refusal });
        }
    }
};

/// Keeps what the document has and this build has no place for, in place of what was kept before.
const unplaced_keep := fn(found: *Found) -> Result(void, saves.Error) {
    let filed := &mut context.settings_file;
    let document := &found.document;
    filed.version_newer = found.version_newer;
    filed.actions = .{};
    filed.layouts = .{};
    filed.fields = .{};
    if filed.memory is .none {
        filed.memory = .some(
            arena.Arena.create(.{ name = "settings of another build", capacity_bytes = UNPLACED_BYTES_MAX })!,
        );
    }
    let .some(memory) := &mut filed.memory else {
        unreachable;
    };
    memory.reset();
    let mut actions := ActionText[].create(memory);
    for wanted in document.actions {
        if wanted.bindings.count > input.BINDINGS_MAX or input.action_find(wanted.name) is .none {
            _ = actions.push(serde.plain_copy(wanted, memory)!)!;
        }
    }
    let mut layouts := LayoutText[].create(memory);
    for layout in document.layouts {
        if layout_find(layout.name) is .none {
            _ = layouts.push(serde.plain_copy(layout, memory)!)!;
        }
    }
    filed.actions = actions.items;
    filed.layouts = layouts.items;
    let mut fields := FieldText[].create(memory);
    for field in found.fields {
        _ = fields.push(
            .{ section = field.section, name = field.name.copy(memory)!, words = field.words.copy(memory)! },
        )!;
    }
    filed.fields = fields.items;
};

/// Whether the document says all that holds and is not as shipped.
const is_all_in := fn(document: *Document) -> b8 {
    let now := &context.settings;
    if document.volumes != now.volumes or document.graphics != now.graphics or document.accessibility
        != now.accessibility {
            return false;
        }
    for row in input.actions() {
        let mut is_named := false;
        for wanted in document.actions {
            is_named = is_named or wanted.name == row.name;
        }
        if not is_named and input.action_is_changed(row.id) {
            return false;
        }
    }
    for layout in now.layouts.items {
        let mut is_named := false;
        for wanted in document.layouts {
            is_named = is_named or wanted.name == layout.name.view();
        }
        if not is_named {
            return false;
        }
    }
    return true;
};

/// Another content has another name, so none is lost to the next.
const name_aside := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    return arena.print(memory, f"settings.refused-{hash.xxh3(bytes):0>16x}.ns");
};

const aside_copy := fn(bytes: Slice(*u8), reason: String, memory: *mut arena.Arena) -> Result(void, saves.Error) {
    if app.is_replaying() {
        return;
    }
    let kept := name_aside(bytes, memory)!;
    saves.write_bytes(kept, bytes)!;
    log.warn("the settings file is kept as it was", .{ reason, kept });
};

/// The file as the newer build left it, once for each version, for a later one has been through a save of this build.
const newer_copy := fn(bytes: Slice(*u8), version: u32, memory: *mut arena.Arena) -> Result(void, saves.Error) {
    let kept := arena.print(memory, f"settings.version-{version}.ns")!;
    if app.is_replaying() or saves.exists(kept) {
        return;
    }
    saves.write_bytes(kept, bytes)!;
    log.info("the settings of a newer build are kept as they were", .{ version, kept });
};

pub const save := fn() -> Result(void, saves.Error) {
    return noted(file_save());
};

const file_save := fn() -> Result(void, saves.Error) {
    if app.is_replaying() {
        // The file is this person's and the session may be another's.
        filed_now(SETTINGS_WRITTEN, SETTINGS_WRITTEN_AT);
        return;
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    // The texts of an error stand until the frame ends.
    defer(.success) memory.scope_end(mark);
    switch saves.read_bytes(FILE, memory) {
        case .value(bytes): {
            if context.settings_file.content != .some(hash.xxh3(bytes)) {
                other_take(bytes, memory)!;
            }
        };
        case .error(.not_found): {};
        case .error(refusal): { return .error(refusal); };
    }
    let bytes := document_write(memory)!.bytes();
    saves.write_bytes(FILE, bytes)!;
    context.settings_file.content = .some(hash.xxh3(bytes));
    filed_now(SETTINGS_WRITTEN, SETTINGS_WRITTEN_AT);
};

/// Takes over what the file was given since it was last read or written, by hand or by a second program, wherever this
/// one has not changed the same. Which actions were changed is not known one by one, so there it is all or none.
const other_take := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(void, saves.Error) {
    aside_copy(bytes, "it was changed by something else since it was read", memory)!;
    let found := switch document_read(bytes, memory) {
        case .value(found): { found };
        case .error(.out_of_memory(_)): { return .error(.out_of_memory); };
        // The copy beside is all there is of it.
        case .error(refusal): {
            log.warn("the settings file could not be read before it was written", .{ refusal });
            return;
        };
    };
    let ours := values_now();
    let kept := &context.settings_file.values_kept;
    let theirs := &found.values;
    values_set(
        .{
            volumes = merged(&ours.volumes, &kept.volumes, &theirs.volumes),
            graphics = merged(&ours.graphics, &kept.graphics, &theirs.graphics),
            accessibility = merged(&ours.accessibility, &kept.accessibility, &theirs.accessibility),
            player_name = if ours.player_name.view() == kept.player_name.view() {
                theirs.player_name
            } else {
                ours.player_name
            },
        },
    );
    if input.action_changes() == context.settings_file.actions_kept {
        actions_take(found.document.actions);
    }
    for layout in found.document.layouts {
        if layout_find(layout.name) is .none and let .error(refusal) := layout_set(layout.name, layout.content) {
            log.warn("a layout rests in the file", .{ layout = layout.name, refusal });
        }
    }
    if let .some(version) := found.version_newer {
        newer_copy(bytes, version, memory)!;
    }
    unplaced_keep(&found)!;
};

/// Field by field: theirs where ours is as it was.
const merged := fn(ours: *$T, before: *T, theirs: *T) -> T {
    let mut both := *ours;
    unroll for field in meta.fields(T) {
        if meta.field_get(*ours, field) == meta.field_get(*before, field) {
            meta.field_set(&mut both, field, meta.field_get(*theirs, field));
        }
    }
    return both;
};

const document_write := fn(memory: *mut arena.Arena) -> Result(String, saves.Error) {
    let now := &context.settings;
    let filed := &context.settings_file;
    let mut actions := ActionText[].create(memory);
    for row in input.actions() {
        if input.action_is_changed(row.id) {
            _ = actions.push(.{ name = row.name, bindings = bindings_whole(row), access = row.access })!;
        }
    }
    for unknown in filed.actions {
        if input.action_find(unknown.name) is .none {
            _ = actions.push(*unknown)!;
        }
    }
    let mut layouts := LayoutText[].create(memory);
    for layout in now.layouts.items {
        _ = layouts.push(.{ name = layout.name.view(), content = layout.content.view() })!;
    }
    for unplaced in filed.layouts {
        if layout_find(unplaced.name) is .none {
            _ = layouts.push(*unplaced)!;
        }
    }
    let document: Document = .{
        volumes = now.volumes,
        graphics = now.graphics,
        accessibility = now.accessibility,
        player_name = player_name(),
        actions = actions.items,
        layouts = layouts.items,
    };
    let mut words := text.Buffer.create(memory);
    // A person's edit would never match a checksum.
    serde.ns_write(&mut words, document, .{ checksum = false }, .write).map_error(
        fn(refusal) saves.Error.content(refusal),
    )!;
    if filed.fields.count == 0 and filed.version_newer is .none {
        return .value(words.view());
    }
    // Each behind the brace that opens its section. They are looked for in what this build wrote alone, where they come
    // in this order and before any text of a person's, for an unknown field may have one of the names inside.
    let known := words.view();
    let mut whole := text.Buffer.create(memory);
    let mut done: u64 = 0;
    if let .some(version) := filed.version_newer {
        // The first line is `ns <format> <version> <checksum>`.
        let own := f" {VERSION} 0\n";
        let .some(at) := text.find(known, own) else {
            unreachable("the first line states the version");
        };
        whole.write(f"{known[..at]} {version} 0\n")!;
        done = at + own.count;
    }
    for section in SECTIONS {
        let opening := if section.count == 0 { ".{" } else { f"{*section} = .{{" };
        let .some(ahead) := text.find(known[done..], opening) else {
            unreachable("every section is written");
        };
        let inside := done + ahead + opening.count;
        whole.write(known[done .. inside])!;
        done = inside;
        for unknown in filed.fields {
            if unknown.section == *section {
                whole.write(f" {unknown.words},")!;
            }
        }
    }
    whole.write(known[done..])!;
    return .value(whole.view());
};

/// All that the file has for the action, while those that fit are as they were read.
const bindings_whole := fn(row: input.ActionRow) -> Slice(*input.Binding) {
    for unplaced in context.settings_file.actions {
        // One that was unknown when it was read may have fewer, and be known after a rerun of `main`.
        let is_cut := unplaced.name == row.name and unplaced.bindings.count > input.BINDINGS_MAX;
        if is_cut and slice.equal(unplaced.bindings[..input.BINDINGS_MAX], row.bindings) {
            return unplaced.bindings;
        }
    }
    return row.bindings;
};
