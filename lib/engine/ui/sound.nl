//! What an interface sounds like, and words for what sounds. The sounds are the style's, by the paths of their files,
//! so a theme changes them too. This file alone knows of `engine/audio`: a program without sound leaves it out.
//!
//! ```nya
//! let mut speaker: sound.Speaker = .{};
//!
//! shown.show(.input, &given, screen);
//! speaker.play(&mut shown);
//! ```
//!
//! ```nya
//! interface.captions(); // in the screen, after what it lies over
//! ```
scope sound;

const asset := scope "engine/asset";
const audio := scope "engine/audio";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const style := scope "engine/ui/style";
const ui := scope "engine/ui";

const Interface := ui.Interface;

/// Over the hardest blow of `engine/audio/surface`, whose priorities go up to 100, so a busy scene drops an explosion
/// before the click of a menu.
const PRIORITY: s32 = 1000;
/// Each cue has a sound of its own at most.
const CLIPS_MAX: u64 = 9;

/// In the order of `audio.Side`.
const SIDES: String[4] = .{ "^", ">", "v", "<" };

/// The sounds of an interface, loaded.
pub const Speaker := struct {
    clips: list.Fixed(Loaded, CLIPS_MAX) = .{};
    /// Which sounds they are, by a hash: a style that is reloaded takes its texts along.
    sounds: u64 = 0;
    /// The paths that would not open since the style came, by a hash, which are not asked for again until it changes.
    failed: list.Fixed(u64, CLIPS_MAX) = .{};
};

const Loaded := struct {
    path: u64;
    clip: asset.Reference(audio.Clip);
};

/// Plays what the last input pass asks for. Call it after each. The sounds of a theme are loaded as it comes, so the
/// first click is heard too.
pub const Speaker.play := fn(speaker: *mut Speaker, interface: *mut Interface($State, $presenter)) {
    let cue := interface.sound_take();
    let .some(store) := context.assets.store else {
        return;
    };
    let sounds := &interface.style.sounds;
    let mut hash: u64 = 0;
    unroll for field in meta.fields(style.Sounds) {
        if field.type == String {
            hash = ui.id_named(hash, meta.field_get(*sounds, field));
        }
    }
    if speaker.sounds != hash {
        speaker.load(store, sounds);
        speaker.sounds = hash;
    }
    let .some(sound) := cue else {
        return;
    };
    let wanted := ui.id_named(0, sound.asset);
    // One that had no room as the style came gets another chance when it is asked for, until that has failed once too.
    if sound.asset != "" and not speaker.has(wanted) and not speaker.has_failed(wanted) {
        if not speaker.open(store, sound.asset) {
            let _ := speaker.failed.push(wanted);
        }
    }
    for loaded in speaker.clips.view() {
        if loaded.path == wanted {
            let _ := context.audio.play(
                store.get(loaded.clip),
                .{ bus = .ui, priority = PRIORITY, pitch_variation_semitones = sound.pitch_semitones },
            );
            return;
        }
    }
};

const Speaker.load := fn(speaker: *mut Speaker, store: *mut asset.Assets, sounds: *style.Sounds) {
    let before := speaker.clips;
    speaker.clips.clear();
    speaker.failed.clear();
    unroll for field in meta.fields(style.Sounds) {
        if field.type == String {
            let path := meta.field_get(*sounds, field);
            if path != "" and not speaker.has(ui.id_named(0, path)) {
                let _ := speaker.open(store, path);
            }
        }
    }
    // After the new ones are open, so one that both styles have is not loaded again.
    for loaded in before.view() {
        store.close(loaded.clip);
    }
};

/// Whether the sound was opened, which it is not where the file is missing or the clips are full.
const Speaker.open := fn(speaker: *mut Speaker, store: *mut asset.Assets, path: String) -> b8 {
    let .value(clip) := store.open_file(audio.Clip, path) else {
        log.warn("a sound of the interface has no room", .{ path });
        return false;
    };
    if speaker.clips.push(.{ path = ui.id_named(0, path), clip }) is .error(_) {
        log.warn("an interface asks for more sounds than its style has", .{ path });
        store.close(clip);
        return false;
    }
    return true;
};

/// Whether the sound of the path that `ui.id_named(0, path)` hashes is loaded.
const Speaker.has := fn(speaker: *Speaker, wanted: u64) -> b8 {
    for loaded in speaker.clips.view() {
        if loaded.path == wanted {
            return true;
        }
    }
    return false;
};

/// Whether opening the sound of that path has failed since the style came.
const Speaker.has_failed := fn(speaker: *Speaker, wanted: u64) -> b8 {
    for failed in speaker.failed.view() {
        if *failed == wanted {
            return true;
        }
    }
    return false;
};

/// Before the program's assets close.
#resource.Release
pub const Speaker.destroy := fn(speaker: *mut Speaker) {
    if let .some(store) := context.assets.store {
        for loaded in speaker.clips.view() {
            store.close(loaded.clip);
        }
    }
    *speaker = .{};
};

/// Words for the sounds and the speech that play now, at the bottom of the surface, each with an arrow to where it
/// comes from. The person's settings say which there are.
pub const Interface.captions := fn(interface: *mut Interface($State, $presenter), site: meta.Location = meta.caller()) {
    let captions := context.audio.captions();
    // Nothing in them reacts, so the input pass has nothing to place.
    if interface.is_input() or captions.count == 0 {
        return;
    }
    // Wrapped, since a line of speech is longer than the room under a scene.
    let panel: ui.Panel = .{ anchor = .bottom, align = .center, overflow = .wrap, is_passive = true };
    if not interface.panel_begin("captions", panel, site) {
        return;
    }
    for caption in captions {
        if not interface.panel_begin("caption", .{ direction = .row, is_frameless = true }) {
            continue;
        }
        // On the side the sound is on, so a glance reads the way before the words.
        let is_right := if let .some(side) := caption.side { side == .right } else { false };
        if let .some(side) := caption.side and not is_right {
            interface.label(SIDES[meta.enum_value(side)]);
        }
        let speaker := caption.speaker_words();
        if speaker != "" {
            interface.label(f"{speaker}:");
        }
        interface.label(caption.words());
        if is_right {
            interface.label(SIDES[1]);
        }
        interface.panel_end();
    }
    interface.panel_end();
};
