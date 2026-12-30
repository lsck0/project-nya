//! Which theme an interface wears: the program's dark, light or high contrast one as the person's system asks, one that
//! was picked by name, and over any of them what the person wrote into a file of their own. All are `.nc` files. Those
//! named in the program are checked while it compiles, those of the person as they load, and each is read again when it
//! changes. One that does not load leaves the look as it was and says why in the log. A file of the person's own that
//! is new is found at the next start.
//!
//! ```nya
//! const EMBER := asset.data(ui.Theme, "themes/ember.nc");
//!
//! let mut themes := theme.Themes.create(.{ application = "gnyame" })!;
//! themes.select(EMBER);
//!
//! // Once a frame, after the assets and before the first pass:
//! themes.apply(&mut interface);
//! ```
//!
//! The person's own file names only what it changes, over whatever is shown:
//!
//! ```nya
//! // ~/.config/gnyame/theme.nc
//! const style: Style = .{ body_size = 18.0, radius = 0.0 };
//! ```
scope theme;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const file := scope "std/file";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const path := scope "std/path";
const serde := scope "std/serde";
const slice := scope "std/slice";
const style := scope "engine/ui/style";
const ui := scope "engine/ui";

const Theme := style.Theme;
const ThemeAsset := asset.Asset(asset.Data(Theme));

/// Of a theme and the person's changes to it. The largest of the program's themes takes a fraction of it.
const COMPOSED_BYTES: u64 = 1 << 20;
const OWN_NAME := "theme.nc";
const EXTENSION := ".nc";

pub const Options := struct {
    /// The directory of the person's settings that holds their `theme.nc`; empty for none.
    application: String = "";
    dark: *Theme = &style.DARK;
    light: *Theme = &style.LIGHT;
    high_contrast: *Theme = &style.HIGH_CONTRAST;
};

pub const Themes := struct {
    options: Options;
    /// What is shown, in one piece: `apply` hands it over, so no reload pulls it from under an interface.
    memory: arena.Arena;
    shown: Theme;
    selected: ?asset.Reference(asset.Data(Theme)) = .none;
    own: ?asset.Reference(asset.Bytes) = .none;
    /// What `shown` was made from.
    made_of: Made = .{};
    /// Another number than before says that `shown` is another.
    revision: u32 = 0;
};

const Made := struct {
    base: ?*Theme = .none;
    selected: u32 = 0;
    own: u32 = 0;
};

pub const Themes.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Themes, arena.OutOfMemory) {
    // The reservation comes last, since a failure after it would leave it, and a failure of it leaves the file's open.
    let own := Themes.own_open(options, site)!;
    let .value(memory) := arena.Arena.create(.{ capacity_bytes = COMPOSED_BYTES }, site) else {
        if let .some(opened) := own and let .some(store) := context.assets.store {
            store.close(opened);
        }
        return .error(.out_of_memory);
    };
    return .value(.{ options, memory, shown = *options.dark, own });
};

/// The person's own file, opened where there is one. Most people have none, so its absence is asked for and is no
/// failed load.
const Themes.own_open := fn(
    options: Options,
    site: meta.Location,
) -> Result(?asset.Reference(asset.Bytes), arena.OutOfMemory) {
    if options.application == "" {
        return .value(.none);
    }
    let .value(directory) := context.environment.user_directory(.configuration, options.application, context.temporary)
        else {
            log.debug("no directory for a theme of the person's own", .{ application = options.application });
            return .value(.none);
        };
    let own := path.join(context.temporary, directory, OWN_NAME)!;
    let .some(store) := context.assets.store else {
        return .value(.none);
    };
    if not file.exists(own).or(false) {
        return .value(.none);
    }
    return .value(.some(store.open_file(asset.Bytes, own, .{}, site)!));
};

#resource.Release
pub const Themes.destroy := fn(themes: *mut Themes) {
    themes.clear();
    if let .some(own) := themes.own and let .some(store) := context.assets.store {
        store.close(own);
    }
    themes.own = .none;
    themes.memory.destroy();
};

/// A theme the program names.
pub const Themes.select := fn(
    themes: *mut Themes,
    $picked: ThemeAsset,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let .some(store) := context.assets.store else {
        log.warn("no theme can be picked without a store of assets", .{ path = picked.source.path });
        return .value(.{});
    };
    let opened := store.open(picked, site)!;
    themes.clear();
    themes.selected = .some(opened);
    return .value(.{});
};

/// The theme `name` of `directory`, as `list` gives them. False for a name that is none, which may come from a settings
/// file or a page and must not lead out of the directory.
pub const Themes.select_named := fn(
    themes: *mut Themes,
    directory: String,
    name: String,
    site: meta.Location = meta.caller(),
) -> Result(b8, arena.OutOfMemory) {
    if not is_name(name) {
        return .value(false);
    }
    let .some(store) := context.assets.store else {
        return .value(false);
    };
    let whole := path.join(context.temporary, directory, f"{name}{EXTENSION}")!;
    let opened := store.open_file(asset.Data(Theme), whole, .{}, site)!;
    themes.clear();
    themes.selected = .some(opened);
    return .value(true);
};

/// Back to the program's own, by what the person's system asks for.
pub const Themes.clear := fn(themes: *mut Themes) {
    if let .some(selected) := themes.selected and let .some(store) := context.assets.store {
        store.close(selected);
    }
    themes.selected = .none;
};

const is_name := fn(name: String) -> b8 {
    for byte in name.bytes() {
        let is_letter := *byte >= 'a' and *byte <= 'z';
        let is_digit := *byte >= '0' and *byte <= '9';
        if not is_letter and not is_digit and *byte != '_' and *byte != '-' {
            return false;
        }
    }
    return name.count > 0;
};

/// The names of the themes in `directory`, in order, for a settings screen to offer. Only that directory is read, and not
/// what lies below it.
pub const list_in := fn(directory: String, memory: *mut arena.Arena) -> Result(Slice(*String), file.Error) {
    let opened := file.Directory.open(directory, context.temporary)!;
    let mut names: list.DynamicArray(String) = .create(memory);
    names.reserve(opened.names.count)!;
    for item in opened.entries() {
        let .value(entry) := item else {
            continue;
        };
        let name := path.stem(entry);
        if path.extension(entry) == EXTENSION and is_name(name) {
            names.push(name.copy(memory)!)!;
        }
    }
    slice.sort(names[..], .some(arena.scratch(memory)));
    return .value(names[..]);
};

/// Gives `interface` the theme that is due. Call it once a frame, after the assets' update and before a pass: a theme
/// that was reloaded is shown from then on. The person's high contrast wins over every pick.
pub const Themes.apply := fn(themes: *mut Themes, interface: *mut ui.Interface($State, $presenter)) {
    let preferences := &interface.state.given.preferences;
    let options := &themes.options;
    let mut base := if preferences.has_high_contrast {
        options.high_contrast
    } else if preferences.is_light {
        options.light
    } else {
        options.dark
    };
    let mut made: Made = .{};
    let mut own: Slice(*u8) = .{};
    if let .some(store) := context.assets.store {
        if let .some(selected) := themes.selected and not preferences.has_high_contrast {
            // Until it is ready the program's own is shown.
            base = if let .some(loaded) := store.get(selected) { &loaded.value } else { base };
            made.selected = store.generation(selected);
        }
        if let .some(reference) := themes.own {
            own = if let .some(loaded) := store.get(reference) { loaded.bytes } else { own };
            made.own = store.generation(reference);
        }
    }
    made.base = .some(base);
    if themes.made_of != made or themes.revision == 0 {
        let is_own_alone := themes.revision != 0 and themes.made_of.base == made.base
            and themes.made_of.selected == made.selected;
        themes.made_of = made;
        themes.compose(base, own, is_own_alone);
        themes.revision +%= 1;
    }
    interface.theme_set(&themes.shown);
};

/// The person's own file laid over `base`, `.none` for one that is broken or that nothing can be drawn with.
const own_read := fn(own: Slice(*u8), base: *Theme, memory: *mut arena.Arena) -> ?Theme {
    // The file names what it changes, and the rest is the theme's.
    switch serde.nc_parse(Theme, own, memory, .{ source = OWN_NAME, base = .some(base) }) {
        case .value(changed): {
            let .some(problem) := changed.style.problem() else {
                return .some(changed);
            };
            log.warn(
                "the person's theme is left out, no interface can be drawn with it",
                .{ field = problem.field, kind = problem.kind },
            );
        };
        case .error(reason): { log.warn("the person's theme is left out", .{ reason }); };
    }
    return .none;
};

/// `is_own_alone` says that only the person's own file is another than before.
const Themes.compose := fn(themes: *mut Themes, picked: *Theme, own: Slice(*u8), is_own_alone: b8) {
    let mut base := picked;
    if let .some(problem) := picked.style.problem() {
        log.warn("a theme no interface can be drawn with is left out", .{ field = problem.field, kind = problem.kind });
        // And not the one before, whose variants went with the version of the file they came from.
        base = themes.options.dark;
    }
    // Read aside first: while the file is broken, as in the middle of an edit, the look before it stays.
    if own.count > 0 and is_own_alone and own_read(own, base, context.temporary) is .none {
        return;
    }
    let mut made := *base;
    themes.memory.reset();
    if own.count > 0 {
        made = own_read(own, base, &mut themes.memory).or(made);
    }
    // It is shown all the same: the person picked it, or is at work on it.
    let is_high := picked == themes.options.high_contrast;
    if let .some(faint) := made.faint(if is_high { style.CONTRAST_HIGH } else { style.CONTRAST_MINIMUM }) {
        log.warn(
            "a theme has colours that are hard to tell apart",
            .{ color = faint.color, ground = faint.ground, variant = faint.variant, contrast = faint.contrast },
        );
    }
    themes.shown = made;
};
