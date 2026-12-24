//! Who speaks in a dialogue and how their text comes up. A game's cast is an enum, and its voices a
//! `Keyed(Speaker, Voice)`, so no line is spoken by someone without one.
scope speaker;

/// How a speaker's lines appear. One for each speaker is what makes two of them read apart. All zero shows a line whole
/// at once.
pub const Reveal := struct {
    letters_per_second: f32 = 0.0;
    /// Held after `.`, `!` and `?`, and after `,`, `;` and `:`, where a space or the end follows, so `3.5` reads through.
    stop_seconds: f32 = 0.0;
    comma_seconds: f32 = 0.0;
    /// How far a shaking letter strays, at scale 1. 0 for a player who asked for less motion.
    shake: f32 = 0.0;
    blip: Blip = .none;
} requires letters_per_second >= 0 and stop_seconds >= 0 and comma_seconds >= 0 and shake >= 0;

/// What plays the voice's sound.
pub const Blip := enum u8 {
    none;
    /// At every letter that is no space.
    letter;
    /// At the first letter of every word.
    word;
};

pub const Voice := struct {
    /// The name shown, a key of the game's texts.
    display: String = "";
    /// Asset paths, "" for none.
    portrait: String = "";
    sound: String = "";
    /// As a multiple of the recording.
    pitch: f32 = 1.0;
    reveal: Reveal = .{};
} requires pitch > 0 and pitch <= 4;
