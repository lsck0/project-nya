//! Encoded sound into samples through SDL_mixer's decoders, whole or a piece at a time. Its mixer is not used: a track
//! of its there is locked while it decodes, which would make the game wait for the device's thread and the other way
//! round.
//!
//! A stream's samples wait in a queue of `AHEAD_SECONDS`, filled by a thread of its own, or by `Streams.fill` where a
//! render without a device must give the same samples every time.
scope decode;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const error := scope "std/error";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const mix := scope "sdl_mixer";
const realtime := scope "engine/audio/realtime";
const sdl := scope "sdl";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// Encoded sounds that play at once.
pub const STREAMS_MAX: u64 = 8;

/// How long a stall of the decoding thread nobody hears.
const AHEAD_SECONDS: u64 = 2;

/// Decoded in one go, so that one long stream does not keep the others waiting.
const PIECE_FRAMES: u64 = 4096;

/// How long the thread sleeps with every queue full. A quarter of a queue, so it comes back in time by itself.
const NAP_MS: s64 = 500;

const CHANNELS_MAX: u32 = 8;

/// The longest sound decoded whole: an hour of stereo at 48 kHz.
const WHOLE_VALUES_MAX: u64 = 345600000;
/// What `whole` may ask of its arena: its list grows in place there and never past `WHOLE_VALUES_MAX`.
pub const WHOLE_BYTES_MAX: u64 = WHOLE_VALUES_MAX * 4;

pub const Error := union {
    /// The bytes are no sound a decoder knows, in SDL's words.
    malformed: String;
    /// It decoded to nothing at all.
    empty;
    too_long;
    out_of_memory;
    /// All `STREAMS_MAX` streams play.
    too_many_streams;
};

/// In memory of its own, since SDL writes over its words at the next failure.
const sdl_reason := fn() -> String {
    let .some(words) := sdl.SDL_GetError() else {
        return "SDL gave no reason";
    };
    let borrowed := text.from_c(words).or("SDL gave a reason that is no UTF-8");
    return f"{borrowed}";
};

pub const Decoder := struct {
    raw: *mut mix.MIX_AudioDecoder;
    channels: u32;
    rate_hz: u32;
};

/// The bytes stay where they are until `close`.
pub const Decoder.open := fn(bytes: Slice(*u8)) -> Result(Decoder, Error) {
    if bytes.count == 0 {
        return .error(.empty);
    }
    let .some(stream) := sdl.SDL_IOFromConstMem(bytes.start, bytes.count) else {
        return .error(.malformed(sdl_reason()));
    };
    // It closes the stream, now if it fails.
    let .some(raw) := mix.MIX_CreateAudioDecoder_IO(stream, true, 0) else {
        return .error(.malformed(sdl_reason()));
    };
    defer(.error) mix.MIX_DestroyAudioDecoder(raw);
    let mut spec: sdl.SDL_AudioSpec = .{ format = sdl.SDL_AUDIO_F32, channels = 0, freq = 0 };
    if not mix.MIX_GetAudioDecoderFormat(raw, &mut spec) {
        return .error(.malformed(sdl_reason()));
    }
    let channels := convert.checked(u32, spec.channels).or(0);
    let rate_hz := convert.checked(u32, spec.freq).or(0);
    if channels == 0 or channels > CHANNELS_MAX or rate_hz == 0 {
        return .error(.malformed(f"a sound of {channels} channels at {rate_hz} Hz"));
    }
    return .value(.{ raw, channels, rate_hz });
};

pub const Decoder.close := fn(decoder: *mut Decoder) {
    mix.MIX_DestroyAudioDecoder(decoder.raw);
};

/// Fills `samples` from the front and returns how many whole frames came, 0 at the end.
pub const Decoder.read := fn(decoder: *mut Decoder, samples: Slice(*mut f32)) -> Result(u64, Error)
requires samples.count > 0 and samples.count % decoder.channels == 0
{
    let spec: sdl.SDL_AudioSpec = .{
        format = sdl.SDL_AUDIO_F32,
        channels = convert.exact(s32, decoder.channels),
        freq = convert.exact(s32, decoder.rate_hz),
    };
    let frame_bytes := 4 * decoder.channels;
    let wanted := math.min(samples.count * 4, 1 << 30);
    let got := mix.MIX_DecodeAudio(decoder.raw, samples.start, convert.exact(s32, wanted), &spec);
    if got < 0 {
        return .error(.malformed(sdl_reason()));
    }
    return .value(convert.exact(u64, got) / frame_bytes);
};

pub const Whole := struct {
    values: Slice(*f32);
    channels: u32;
    rate_hz: u32;
};

/// Decodes all of `bytes` into `memory`, which holds the samples and nothing else, so that the list grows where it stands
/// and no earlier, smaller buffer stays behind.
pub const whole := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(Whole, Error) {
    let mut decoder := Decoder.open(bytes)!;
    defer decoder.close();
    let mut values: f32[] = .create(memory);
    let mut piece: f32[PIECE_FRAMES * CHANNELS_MAX] = .{};
    loop limit none {
        let frames := decoder.read(piece[0 .. PIECE_FRAMES * decoder.channels])!;
        if frames == 0 {
            break;
        }
        let needed := values.items.count + frames * decoder.channels;
        if needed > WHOLE_VALUES_MAX {
            return .error(.too_long);
        }
        if needed > values.capacity {
            // Doubled, but never past the longest sound, so that an arena of `WHOLE_BYTES_MAX` is always enough.
            values.reserve(math.min(math.max(values.capacity * 2, needed), WHOLE_VALUES_MAX))!;
        }
        values.append(piece[0 .. frames * decoder.channels])!;
    }
    if values.items.count == 0 {
        return .error(.empty);
    }
    return .value(.{ values = values.items, channels = decoder.channels, rate_hz = decoder.rate_hz });
};

// STREAMS

const QUEUED: u64 = 0;
const DECODED: u64 = 1;
const LOOPS: u64 = 2;

const STREAM: live.Kind = .{
    name = "sound stream",
    numbers = .{ .{ name = "queued frames", bound = .refuses }, .{ name = "decoded frames" }, .{ name = "loops" } },
    states = .{ "playing", "ended", "failed" },
};

const ENDED: u64 = 1;
const FAILED: u64 = 2;

/// Beside its samples, a stream's own record and what an arena keeps between two pushes.
const STREAM_BYTES: u64 = 4096;

/// The least an arena for a stream holds, which two seconds of stereo at 48 kHz fit in, so a slot's arena is mostly reused.
const STREAM_BYTES_MIN: u64 = 1 << 20;

const FREE: u32 = 0;
/// Made by the game, and the filling side's from here on.
const OPEN: u32 = 1;
/// The mixer has let go of it, so the filling side may close it.
const CLOSING: u32 = 2;

/// Changes hands with `state`: free it is the game's, else the filling side's.
@synchronizes
const Slot := struct {
    state: atomic.Atomic(u32) = .{};
    stream: ?*mut Stream = .none;
    /// The arena of the stream that was here, reset and kept for the next one. The game's, with `memory_release`.
    spare: ?arena.Arena = .none;
};

/// All but `queue`, which the mixer reads, is the filling side's.
const Stream := struct {
    queue: realtime.SampleQueue;
    bytes: Slice(*u8);
    name: String;
    decoder: Decoder;
    memory: arena.Arena;
    loop_frame: ?u64;
    /// Frames still to be thrown away to reach a loop's start.
    skipped: u64 = 0;
    /// Frames since the start or the last time round. A loop that gives none would go round for ever.
    round_frames: u64 = 0;
    is_over: b8 = false;
    object: live.Object;
};

pub const Options := struct {
    /// What the list of resources calls it. It stays as long as the bytes.
    name: String;
    /// The frame a loop goes back to, `.none` for once through.
    loop_frame: ?u64 = .none;
};

pub const Streams := struct {
    slots: Slot[STREAMS_MAX] = .{};
    /// `.none` where the caller fills.
    worker: ?thread.Thread = .none;
    wake: ?thread.Semaphore = .none;
    is_stopping: atomic.Atomic(b8) = .{};
};

/// Starts the thread that fills. Without it `fill` does.
pub const Streams.start := fn(streams: *mut Streams) -> Result(void, error.Error)
requires streams.worker is .none
{
    let wake := thread.Semaphore.create(.{ name = "audio.decode" })!;
    defer(.error) wake.destroy();
    streams.is_stopping.store(false, .relaxed);
    let worker := thread.start(
        .{ name = "audio.decode", context = context.for_thread(.{}) },
        fn[streams, wake]() {
            while not streams.is_stopping.load(.acquire) limit none {
                if not streams.fill_piece() {
                    _ = wake.wait_for(time.milliseconds(NAP_MS));
                }
            }
        },
    )!;
    streams.wake = .some(wake);
    streams.worker = .some(worker);
};

/// The mixer runs no more, so nothing reads a queue.
pub const Streams.stop := fn(streams: *mut Streams) {
    if let .some(worker) := streams.worker and let .some(wake) := streams.wake {
        streams.is_stopping.store(true, .release);
        wake.post();
        worker.join();
        wake.destroy();
        streams.worker = .none;
        streams.wake = .none;
    }
    for slot in streams.slots[..] {
        if slot.state.load(.acquire) != FREE {
            slot.close();
        }
        slot.memory_release();
        slot.spare_destroy();
    }
};

/// A stream to play once. The mixer reads the queue, and `close` takes the number.
pub const Opened := struct {
    index: u32;
    queue: *realtime.SampleQueue;
    channels: u32;
    rate_hz: u32;
};

/// Decodes `bytes` from the front. They stay where they are until the stream is closed for good, `is_busy`.
pub const Streams.open := fn(streams: *mut Streams, bytes: Slice(*u8), options: Options) -> Result(Opened, Error) {
    let .some(index) := streams.slot_free() else {
        return .error(.too_many_streams);
    };
    let slot := &mut streams.slots[index];
    let mut decoder := Decoder.open(bytes)!;
    defer(.error) decoder.close();
    // `fill` waits for room for a piece, which two seconds at a very low rate are not.
    let frames := math.max(AHEAD_SECONDS * decoder.rate_hz, 2 * PIECE_FRAMES);
    let values := frames * decoder.channels;
    let mut memory := slot.memory_take(values * 4 + STREAM_BYTES)!;
    defer(.error) memory.destroy();
    let samples := memory.push_uninitialized(f32, values)!;
    let stream := memory.push_uninitialized(Stream, 1)!.start;
    let object := context.live.open(&STREAM, options.name, meta.caller());
    context.live.capacity_set(object, QUEUED, frames);
    *stream = .{
        queue = .{ values = samples, channels = decoder.channels },
        bytes,
        name = options.name,
        decoder,
        memory,
        loop_frame = options.loop_frame,
        object,
    };
    // The first piece here, so that a sound starts with its first block whatever the thread is doing.
    _ = stream.fill();
    slot.stream = .some(stream);
    slot.state.store(OPEN, .release);
    streams.wake_up();
    return .value(.{ index, queue = &stream.queue, channels = decoder.channels, rate_hz = decoder.rate_hz });
};

/// The mixer has ended the sound that read it.
pub const Streams.close := fn(streams: *mut Streams, index: u32) {
    let slot := &mut streams.slots[index];
    slot.state.store(CLOSING, .release);
    if streams.worker is .none {
        slot.close();
    }
    streams.wake_up();
};

/// Whether a stream still reads `bytes`.
pub const Streams.is_busy := fn(streams: *Streams, bytes: Slice(*u8)) -> b8 {
    for slot in streams.slots[..] {
        if slot.state.load(.acquire) != FREE and let .some(stream) := slot.stream {
            if meta.address(stream.bytes.start) == meta.address(bytes.start) {
                return true;
            }
        }
    }
    return false;
};

/// Fills every queue to the brim, on the caller's thread.
pub const Streams.fill := fn(streams: *mut Streams)
requires streams.worker is .none
{
    while streams.fill_piece() limit none {}
};

pub const Streams.wake_up := fn(streams: *Streams) {
    if let .some(wake) := streams.wake {
        wake.post();
    }
};

/// A piece for each stream with room, and an end to those that are closing. False when there was nothing to do.
const Streams.fill_piece := fn(streams: *mut Streams) -> b8 {
    let mut has_worked := false;
    for slot in streams.slots[..] {
        let state := slot.state.load(.acquire);
        if state == CLOSING {
            slot.close();
        }
        if state == OPEN and let .some(stream) := slot.stream {
            has_worked = stream.fill() or has_worked;
        }
    }
    return has_worked;
};

const Streams.slot_free := fn(streams: *mut Streams) -> ?u64 {
    for index in 0 .. STREAMS_MAX {
        if streams.slots[index].state.load(.acquire) == FREE {
            streams.slots[index].memory_release();
            return .some(index);
        }
    }
    return .none;
};

/// The filling side's last act on a stream.
const Slot.close := fn(slot: *mut Slot) {
    if let .some(stream) := slot.stream {
        stream.decoder.close();
        context.live.close(stream.object);
    }
    slot.state.store(FREE, .release);
};

/// The game's, once the slot is free. The arena is reset and kept for the next stream of the slot.
const Slot.memory_release := fn(slot: *mut Slot) {
    let .some(stream) := slot.stream else {
        return;
    };
    slot.stream = .none;
    // The stream lies in the arena it holds, so the arena is taken out first.
    let mut memory := stream.memory;
    memory.reset();
    slot.spare = .some(memory);
};

/// An arena of `bytes` at least: the slot's spare where it is big enough, else a new one.
const Slot.memory_take := fn(slot: *mut Slot, bytes: u64) -> Result(arena.Arena, arena.OutOfMemory) {
    if let .some(spare) := slot.spare {
        slot.spare = .none;
        if spare.capacity_bytes >= bytes {
            return .value(spare);
        }
        let mut too_small := spare;
        too_small.destroy();
    }
    return arena.Arena.create(.{ name = "audio.stream", capacity_bytes = math.max(bytes, STREAM_BYTES_MIN) });
};

/// The game's, when the streams stop for good.
const Slot.spare_destroy := fn(slot: *mut Slot) {
    let .some(spare) := slot.spare else {
        return;
    };
    slot.spare = .none;
    let mut memory := spare;
    memory.destroy();
};

/// Decodes one piece into the queue. False where it is full or the sound is over.
const Stream.fill := fn(stream: *mut Stream) -> b8 {
    let queue := &stream.queue;
    if stream.is_over or queue.room() < PIECE_FRAMES {
        return false;
    }
    let out := queue.next(PIECE_FRAMES);
    let frames := switch stream.decoder.read(out) {
        case .value(got): { got };
        case .error(failure): {
            stream.fail(failure);
            return false;
        };
    };
    if frames == 0 {
        return stream.come_round();
    }
    // Decoders cannot jump, so a loop's start is reached by throwing away what lies before it.
    let dropped := math.min(stream.skipped, frames);
    stream.skipped -= dropped;
    if dropped > 0 {
        let channels: u64 = queue.channels;
        for index in 0 .. (frames - dropped) * channels {
            out[index] = out[dropped * channels + index];
        }
    }
    let kept := frames - dropped;
    stream.round_frames += kept;
    queue.advance(kept);
    if live.IS_MEASURING {
        context.live.set(stream.object, QUEUED, queue.capacity() - queue.room());
        context.live.add(stream.object, DECODED, kept);
    }
    return true;
};

/// At the end of the bytes: back to a loop's start, or over.
const Stream.come_round := fn(stream: *mut Stream) -> b8 {
    let .some(start) := stream.loop_frame else {
        stream.end(ENDED);
        return false;
    };
    if stream.round_frames == 0 {
        log.warn("a sound loops back to its end, so it plays once", .{ sound = stream.name, loop_frame = start });
        stream.end(ENDED);
        return false;
    }
    let again := switch Decoder.open(stream.bytes) {
        case .value(decoder): { decoder };
        case .error(failure): {
            stream.fail(failure);
            return false;
        };
    };
    stream.decoder.close();
    stream.decoder = again;
    stream.skipped = start;
    stream.round_frames = 0;
    context.live.add(stream.object, LOOPS);
    return true;
};

const Stream.fail := fn(stream: *mut Stream, failure: Error) {
    log.warn("a sound stopped decoding", .{ sound = stream.name, reason = f"{failure:?}" });
    context.live.failed(stream.object, "decoding");
    stream.end(FAILED);
};

const Stream.end := fn(stream: *mut Stream, state: u64) {
    stream.is_over = true;
    context.live.state_set(stream.object, state);
    stream.queue.end.store(stream.queue.written.load(.relaxed), .release);
};
