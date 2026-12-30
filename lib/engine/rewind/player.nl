//! Playing a history like a film: pause, run backwards, run again at another speed, jump. It drives the ticks in place
//! of the game's loop, so the game writes one call and has all of it.
//!
//! ```nya
//! #app.System.{ phase = .tick }
//! const past_tick := fn(tick: app.Tick) {
//!     let state := &mut context.state;
//!     state.player.tick(&mut state.monsters, &mut state.rest, input_read(), monsters_step);
//! };
//! ```
//!
//! That is a system of the game's clock, so that a tick run again is known by the number of the step that ran it. A
//! game paused with `app.game_pause_set` runs no such system, and the timeline stands still with it. To look at the
//! past, pause the player instead: `player.play(.paused)`.
scope player;

const container := scope "std/container";
const error := scope "std/error";
const io := scope "std/io";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const rewind := scope "engine/rewind";
const text := scope "std/text";
const world := scope "engine/world";

pub const Mode := enum u8 {
    /// The game runs and every tick is kept.
    live;
    paused;
    backward;
    /// What was kept runs again, up to the newest tick, and stops there.
    replay;
};

pub const SPEED_MAX: u32 = 64;

/// The newest markers stand.
pub const MARKERS_KEPT: u64 = 1024;
const LABEL_MAX: u64 = 64;

pub const MarkerKind := enum u8 { error; warning; note; seek; resumed; };

/// A point on the timeline worth going back to.
pub const Marker := struct {
    tick: u64;
    kind: MarkerKind;
    label: list.Fixed(char, LABEL_MAX) = .{};
};

/// `1840 error: tick 1839 ran differently`
pub const Marker.format := fn(marker: *Marker, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{marker.tick} {marker.kind}: ")!;
    // The label is encoded once and written once, not one format step a character.
    let mut bytes := meta.unwritten(u8[LABEL_MAX * 4]);
    let mut count: u64 = 0;
    for character in marker.label {
        let encoded := text.encode(*character);
        for index in 0 .. encoded.count {
            bytes[count + index] = encoded.bytes[index];
        }
        count += encoded.count;
    }
    let .value(label) := text.from_utf8(bytes[0 .. count]) else {
        unreachable("the characters of a label encode to UTF-8");
    };
    out.write(label)!;
};

pub const Player := struct(E: type, Rest: type, Input: type) {
    past: rewind.History(E, Rest, Input);
    mode: Mode = .live;
    /// Ticks for every one the loop gives, backwards and in a replay.
    speed: u32 = 1;
    requested: ?u64 = .none;
    markers: container.Ring(Marker, MARKERS_KEPT) = .{};
    next: u64;
};

/// `first` is the number of the first tick kept, and the others count on from it. They are not the game's steps.
pub const Player.create := fn(past: rewind.History($E, $Rest, $Input), first: u64) -> Player(E, Rest, Input) {
    return .{ past, next = first };
};

/// A label longer than 64 characters loses its end.
pub const Player.mark := fn(player: *mut Player($E, $Rest, $Input), kind: MarkerKind, label: String) {
    let mut marker: Marker = .{ tick = player.past.cursor, kind };
    for character in label {
        if marker.label.push(character) is .error(_) {
            break;
        }
    }
    _ = player.markers.push_overwriting(marker);
};

/// Speed 0 is 1.
pub const Player.play := fn(player: *mut Player($E, $Rest, $Input), mode: Mode, speed: u32 = 1) {
    if mode == .live and player.past.is_behind() {
        player.mark(.resumed, "");
        player.past.resume();
    }
    if mode == .live and player.past.count > 0 {
        player.next = player.past.cursor + 1;
    }
    player.mode = mode;
    player.speed = math.clamp(speed, 1 ..= SPEED_MAX);
};

/// Goes there at the next `tick`, between two ticks and never within one, so a button may call it from anywhere. The
/// game then stands still until `play`.
pub const Player.seek := fn(player: *mut Player($E, $Rest, $Input), tick: u64) {
    player.requested = .some(tick);
    player.mode = .paused;
};

/// What one call of `tick` did.
pub const Ran := union {
    nothing;
    /// The game went on by this tick.
    lived: u64;
    sought: rewind.Sought;
};

/// One tick of the loop. Live it runs `step` with `input` and keeps it, and otherwise it moves through what was kept,
/// where `input` goes unheard.
pub const Player.tick := fn(
    player: *mut Player($E, $Rest, $Input),
    kept: *mut world.World(E),
    rest: *mut Rest,
    input: Input,
    $step: fn(kept: *mut world.World(E), rest: *mut Rest, tick: u64, input: *Input),
) -> Ran {
    let target := player.target();
    if player.requested is .some(_) {
        player.requested = .none;
        player.mark(.seek, "");
    }
    if player.mode == .live {
        let tick := player.next;
        step(kept, rest, tick, &input);
        player.past.capture(kept, rest, tick, input);
        player.next += 1;
        return .lived(tick);
    }
    let .some(tick) := target else {
        player.mode = .paused;
        return .nothing;
    };
    if tick == player.past.cursor {
        return .nothing;
    }
    switch player.past.seek(kept, rest, tick, step) {
        case .value(sought): {
            if let .some(first) := sought.diverged {
                player.mark(.error, f"tick {first} ran differently");
            }
            return .sought(sought);
        };
        case .error(failure): {
            log.warn("the timeline does not go there", .{ tick, why = f"{failure}" });
            player.mode = .paused;
            return .nothing;
        };
    }
};

/// Where the next `tick` goes when the game does not run, `.none` at either end.
const Player.target := fn(player: *Player($E, $Rest, $Input)) -> ?u64 {
    if player.requested is .some(_) {
        return player.requested;
    }
    let cursor := player.past.cursor;
    return switch player.mode {
        case .live: { .none };
        case .paused: { .some(cursor) };
        case .replay: {
            if cursor == player.past.newest {
                .none
            } else {
                .some(math.min(cursor + player.speed, player.past.newest))
            }
        };
        case .backward: {
            if let .some(oldest) := player.past.oldest() and cursor > oldest {
                .some(math.max(cursor - math.min(cursor, player.speed), oldest))
            } else {
                .none
            }
        };
    };
};

/// `paused at 1840 of 1200..2020, 3 markers`, then a line a marker.
pub const Player.format := fn(
    player: *Player($E, $Rest, $Input),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let past := &player.past;
    out.write(f"{player.mode} at {past.cursor} of {past.oldest().or(past.newest)}..{past.newest}")!;
    out.write(f", {player.markers.count} markers\n")!;
    for marker in player.markers {
        out.write(f"  {*marker}\n")!;
    }
};
