//! A session as a file: how it started, what every tick was told, and digests along the way. The same build runs it
//! again to the same states and says at which tick it did not, so a bug report is a file that shows the bug.
//!
//! ```nya
//! monsters_step(&mut monsters, &mut rest, tick, &input);
//! recording.push(tick, input, fn[monsters]() monsters.digest())!;
//! // When something went wrong:
//! recording.save("crash.ns", "a crate fell through the floor")!;
//! ```
//!
//! `app.record` keeps a program's events and frame times, below the game. This keeps what the ticks were given, the
//! other players' commands with it, so a host's recording needs no network to run again.
scope recording;

const arena := scope "std/arena";
const error := scope "std/error";
const file := scope "std/file";
const hash := scope "std/crypto/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const serde := scope "std/serde";
const text := scope "std/text";
const value := scope "engine/world/value";
const world := scope "engine/world";

/// The version of the file, not of the game: a game's own input type is checked by its schema.
pub const RECORDING_VERSION: u32 = 1;

/// As much as `load` takes unless it is told otherwise: a day at 60 ticks a second.
pub const TICKS_MAX: u64 = 5_184_000;

/// Ticks told the same, which most are: a player holds a key for longer than a tick.
const Run := struct(Input: type) {
    ticks: u32;
    input: Input;
};

const Checked := struct { tick: u64; digest: u64; };

const Contents := struct(Input: type) {
    version: u32 = RECORDING_VERSION;
    build: String;
    program: String;
    arguments: Slice(*String);
    reason: String = "";
    seed: u64;
    first: u64;
    ticks: u64;
    runs: Slice(*Run(Input));
    digests: Slice(*Checked);
};

const TICKS: u64 = 0;
const RUNS: u64 = 1;

const RECORDING: live.Kind = .{ name = "rewind recording", numbers = .{ .{ name = "ticks" }, .{ name = "runs" } } };

pub const RecordingError := union {
    file: file.Error;
    /// It is no recording, or one of another input type.
    serde: serde.Error;
    /// Made by another build, whose ticks are others: it would report a divergence that is no bug.
    other_build: struct { recorded: String; running: String; };
    newer: u32;
    /// `clear` was called, or the ticks have a gap, so no replay can start where it did.
    not_whole;
    /// More ticks than `load` was told to take. A few bytes can ask for years of them.
    too_long: u64;
    out_of_memory: arena.OutOfMemory;
};

pub const RecordingError.format := fn(
    failure: *RecordingError,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .file(cause): { out.write(f"{cause}")!; };
        case .serde(cause): { out.write(f"{cause}")!; };
        case .other_build(builds): {
            out.write(f"the recording is of build {builds.recorded}, and this is {builds.running}")!;
        };
        case .newer(version): { out.write(f"the recording's version {version} is newer than this program")!; };
        case .not_whole: { out.write("the recording has a gap")!; };
        case .too_long(ticks): { out.write(f"the recording has {ticks} ticks, more than it may")!; };
        case .out_of_memory(cause): { out.write(f"{cause}")!; };
    }
};

/// It grows by a run where the input changes and by a digest every `digest_every` ticks, in its own memory.
pub const Recording := struct(Input: type) {
    memory: arena.Arena;
    seed: u64;
    first: u64 = 0;
    ticks: u64 = 0;
    digest_every: u32;
    runs: list.DynamicArray(Run(Input));
    digests: list.DynamicArray(Checked);
    is_whole: b8 = true;
    object: live.Object;
} requires value.is_plain(Input) and Input: serde.Serializable;

/// `seed` is the one the game started with. `bytes_max` ends the recording, never the game.
pub const Recording.create := fn(
    seed: u64,
    digest_every: u32 = 120,
    bytes_max: u64 = 268435456,
    site: meta.Location = meta.caller(),
) -> Result(*mut Recording($Input), arena.OutOfMemory)
requires digest_every > 0
{
    let mut kept := arena.Arena.create(.{ name = "rewind recording", capacity_bytes = bytes_max }, site)!;
    defer(.error) kept.destroy(site);
    let recording := &mut (kept.push_uninitialized(Recording(Input), 1, site)!)[0];
    *recording = .{
        memory = kept,
        seed,
        digest_every,
        runs = .{},
        digests = .{},
        object = context.live.open(&RECORDING, "recording", site),
    };
    // They grow in the arena where it now lies.
    recording.runs = .create(&mut recording.memory, site);
    recording.digests = .create(&mut recording.memory, site);
    return .value(recording);
};

#resource.Release
pub const Recording.close := fn(recording: *mut Recording($Input), site: meta.Location = meta.caller()) {
    context.live.close(recording.object, site);
    // The recording stands in this memory, so it is taken out before it goes.
    let mut kept := recording.memory;
    kept.destroy(site);
};

/// After each tick, with the input it ran with and the world's digest after it, which `digest` works out only on the
/// ticks that keep one, one in `digest_every`. `tick` is the one the step was given, which a replay gives it again.
/// Beside a `History` that is the history's own: when the world goes back it does too, and the recording ends as
/// `.not_whole` where the number of the game's step would hide it.
pub const Recording.push := fn(
    recording: *mut Recording($Input),
    tick: u64,
    input: Input,
    $digest: fn() -> u64,
) -> Result(void, RecordingError) {
    if recording.ticks == 0 {
        recording.first = tick;
    } else if tick < recording.first or tick - recording.first != recording.ticks {
        recording.is_whole = false;
    }
    if not recording.is_whole {
        return .error(.not_whole);
    }
    let count := recording.runs.items.count;
    if count > 0 and value.is_same(&recording.runs[count - 1].input, &input) and recording.runs[count - 1].ticks
        < u32.maximum {
            recording.runs[count - 1].ticks += 1;
        } else if recording.runs.push(.{ ticks = 1, input }) is .error(_) {
            return recording.full();
        }
    recording.ticks += 1;
    if (recording.ticks - 1) % recording.digest_every == 0
        and recording.digests.push(.{ tick, digest = digest() }) is .error(_) {
            return recording.full();
        }
    context.live.set(recording.object, TICKS, recording.ticks);
    context.live.set(recording.object, RUNS, recording.runs.items.count);
    return .value(.{});
};

const Recording.full := fn(recording: *mut Recording($Input)) -> Result(void, RecordingError) {
    recording.is_whole = false;
    context.live.failed(recording.object, "its memory is full");
    log.warn("the recording is full and ends", .{ ticks = recording.ticks });
    return .error(.not_whole);
};

/// How much of the executable is read at a time to hash it.
const BUILD_PIECE_BYTES: u64 = 65536;
/// What a saved file holds beside its runs and digests, apart from the arguments and the text of the reason: its
/// numbers, the build's name and the names of the fields.
const SAVE_HEADER_BYTES: u64 = 1024;

/// The build a recording holds to: the executable, hashed.
const build_name := fn() -> Result(String, RecordingError) {
    let digest := build_digest()!;
    return .value(f"{digest}");
};

/// The executable read in pieces, so that no copy of the program stands in memory.
const build_digest := fn() -> Result(hash.Digest(hash.SHA256_BYTES), RecordingError) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut program := file.File.open(context.environment.executable).or_error(.file)!;
    defer program.close();
    let piece := context.temporary.push_uninitialized(u8, BUILD_PIECE_BYTES).or_error(.out_of_memory)!;
    let mut running := hash.Sha256.create();
    loop limit none {
        let count := program.read(piece).or_error(.file)!;
        if count == 0 {
            break;
        }
        running.write(piece[0 .. count]);
    }
    return .value(running.finish());
};

/// How many bytes `save` is to take: a little more than it writes, so that the buffer is made once.
const Recording.save_bytes_estimate := fn(recording: *Recording($Input), reason: String) -> u64 {
    let environment := &context.environment;
    let mut count := SAVE_HEADER_BYTES + reason.count + environment.executable.count;
    for argument in environment.arguments {
        count += argument.count + 8;
    }
    return count + recording.runs.items.count * meta.size_of(Run(Input))
        + recording.digests.items.count * meta.size_of(Checked);
};

/// Written whole or not at all, and readable by this user alone: it holds what every player did.
pub const Recording.save := fn(
    recording: *Recording($Input),
    path: String,
    reason: String = "",
) -> Result(void, RecordingError) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let environment := &context.environment;
    let mut out := list.DynamicArray(u8).create(context.temporary);
    out.reserve(recording.save_bytes_estimate(reason)).or_error(.out_of_memory)!;
    let contents: Contents(Input) = .{
        build = build_name()!,
        program = environment.executable,
        arguments = environment.arguments,
        reason,
        seed = recording.seed,
        first = recording.first,
        ticks = recording.ticks,
        runs = recording.runs.items,
        digests = recording.digests.items,
    };
    serde.ns_write_binary(&mut out, contents).or_error(.serde)!;
    file.write(path, out.items, .{ is_private = true }).or_error(.file)!;
    log.info("a recording was saved", .{ path, ticks = recording.ticks, bytes = out.items.count, reason });
    return .value(.{});
};

/// A recording read back, in `memory`. The file is taken for what anybody may have written: the build it names proves
/// nothing, since anyone can hash the program.
pub const Loaded := struct(Input: type) { contents: Contents(Input); };

pub const load := fn(
    Input: type,
    path: String,
    memory: *mut arena.Arena,
    ticks_max: u64 = TICKS_MAX,
) -> Result(Loaded(Input), RecordingError) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let bytes := file.read_all(path, context.temporary).or_error(.file)!;
    let contents := serde.ns_parse(Contents(Input), bytes, memory, path).or_error(.serde)!;
    if contents.version > RECORDING_VERSION {
        return .error(.newer(contents.version));
    }
    let running := build_name()!;
    if contents.build != running {
        return .error(
            .other_build(
                .{ recorded = contents.build, running = arena.print(memory, running).or_error(.out_of_memory)! },
            ),
        );
    }
    if contents.ticks > ticks_max {
        return .error(.too_long(contents.ticks));
    }
    // The tick after the last one has to be a number too.
    if contents.ticks > u64.maximum - contents.first {
        return .error(.not_whole);
    }
    let mut ticks: u64 = 0;
    for run in contents.runs {
        ticks += u64.(run.ticks);
    }
    if ticks != contents.ticks {
        return .error(.not_whole);
    }
    // A replay takes the digests in their order, so one out of place would leave all after it unchecked.
    let mut next := contents.first;
    for checked in contents.digests {
        if checked.tick < next or checked.tick - contents.first >= contents.ticks {
            return .error(.not_whole);
        }
        next = checked.tick + 1;
    }
    return .value(.{ contents });
};

/// What a replay found.
pub const Replayed := struct {
    ticks: u64;
    checked: u32;
    /// The first digest that was not as recorded: the tick that went another way lies between the digest before and it.
    diverged: ?struct { tick: u64; recorded: u64; reached: u64; };
};

/// Runs the whole of it from a world as the game starts one with `loaded.seed()`. It goes on past a divergence only
/// when `is_through`, for a crash that comes later still.
///
/// These steps never ran in this program, so `app.is_running_again` does not hold: the fades and tweens they ask for
/// start, all within the call.
pub const Loaded.replay := fn(
    loaded: *Loaded($Input),
    kept: *mut world.World($E),
    rest: *mut $Rest,
    $step: fn(kept: *mut world.World(E), rest: *mut Rest, tick: u64, input: *Input),
    is_through: b8 = false,
) -> Replayed {
    let contents := &loaded.contents;
    let mut found: Replayed = .{ ticks = 0, checked = 0, diverged = .none };
    let mut tick := contents.first;
    @trace("rewind.replay") {
        for run in contents.runs {
            for _ in 0 .. run.ticks {
                step(kept, rest, tick, &run.input);
                if found.checked < contents.digests.count and contents.digests[found.checked].tick == tick {
                    let recorded := contents.digests[found.checked].digest;
                    let reached := kept.digest();
                    if recorded != reached and found.diverged is .none {
                        log.error("the replay went another way", .{ tick, recorded, reached });
                        found.diverged = .some(.{ tick, recorded, reached });
                        if not is_through {
                            return found;
                        }
                    }
                    found.checked += 1;
                }
                tick += 1;
                found.ticks += 1;
            }
        }
    }
    log.info(
        "a recording ran again",
        .{ ticks = found.ticks, checked = found.checked, went_another_way = found.diverged is .some(_) },
    );
    return found;
};

pub const Loaded.seed := fn(loaded: *Loaded($Input)) -> u64 {
    return loaded.contents.seed;
};

pub const Loaded.reason := fn(loaded: *Loaded($Input)) -> String {
    return loaded.contents.reason;
};
