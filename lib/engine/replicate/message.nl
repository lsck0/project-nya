//! What a host and its players say to each other, by the first byte of each message. Snapshots and commands go
//! unreliably, since a newer one makes a lost one worthless, and all the rest arrives, in order.
scope message;

const convert := scope "std/convert";
const error := scope "std/error";
const frame := scope "engine/replicate/frame";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const manifest := scope "engine/replicate/manifest";
const meta := scope "std/meta";
const plain := scope "std/serde/plain";
const text := scope "std/text";
const value := scope "engine/world/value";
const wire := scope "std/wire";

/// Changed with any change of what follows here.
pub const VERSION: u32 = 2;

pub const Kind := enum u8 {
    // From a player.
    hello;
    commands;
    said;
    // From the host.
    welcome;
    refused;
    snapshot;
    joined;
    left;
    told;
};

/// The first message, and the only one a host reads before it lets a player in.
/// `VERSION` stands before it, so any two builds can tell each other that they differ.
pub const Hello := struct {
    /// What of an entity, an input and an event goes over, as a number. Two builds that differ there misread each
    /// other.
    schema: u64;
    name: String;
    /// Where the player's own ticks stand: the commands begin after it.
    tick: u64;
    contents: Slice(*manifest.Entry);
};

pub const HELLO_BYTES_MAX: u64 = 32768;

/// The longest event of a player's, its kind included.
pub const EVENT_BYTES_MAX: u64 = 4096;

pub const Welcome := struct {
    player: frame.Player;
    /// How long the host's ticks are, in nanoseconds.
    tick_length: s64;
    /// One snapshot in so many ticks.
    interval: u32;
    /// No slot of the host's world is this high.
    slots: u32;
    /// The pace the player's own events keep to.
    events_per_second: u32;
};

pub const Refusal := union {
    version: struct { host: u32; player: u32; };
    /// One version, and other fields or types.
    schema;
    contents: manifest.Mismatch;
    full;
};

pub const Refusal.format := fn(
    refusal: *Refusal,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    switch *refusal {
        case .version(both): { out.write(f"the host speaks version {both.host}, and this is {both.player}")!; };
        case .schema: { out.write("the host runs another build of the game")!; };
        case .contents(mismatch): { mismatch.format(out, options)!; };
        case .full: { out.write("the host is full")!; };
    }
};

/// One input, and which tick of the player's own it was for.
///
/// An input outlives the message it came in, so it holds no text and no list. What a player may not press is said by
/// its type, `turn: Turn` with `const Turn := distinct f32 requires value >= -1.0 and value <= 1.0;`: a command with
/// anything else is refused before the game sees it.
pub const Command := struct(Input: type) {
    tick: u64;
    input: Input;
} requires is_input(Input);

pub const is_input := fn(T: type) -> b8 {
    return plain.is_plain(T) and plain.plain_bytes_max(T) is .some(_);
};

/// How many of the newest inputs each packet holds, so three packets in a row may be lost without one.
pub const RUN_MAX: u64 = 4;
/// Parts of a tick a view is told in.
pub const VIEW_PARTS: f64 = 256.0;

/// What a command message says beside its inputs.
pub const Acknowledged := struct {
    /// The newest snapshot the player has, 0 for none.
    snapshot: u64;
    /// How far behind it the player draws, in ticks.
    behind: f64;
};

/// `run` in rising ticks without a gap. It fails on an input with a float that is not finite.
pub const commands_write := fn(
    out: *mut wire.Writer,
    seen: Acknowledged,
    run: Slice(*Command($Input)),
) -> Result(void, plain.WriteError)
requires run.count > 0 and run.count <= RUN_MAX
{
    out.byte(meta.enum_value(Kind.commands));
    out.unsigned(seen.snapshot);
    out.unsigned(convert.saturate(u64, seen.behind * VIEW_PARTS));
    out.byte(convert.truncate(u8, run.count));
    out.unsigned(run[0].tick);
    for index in 0 .. run.count {
        // Most inputs are the one before, and take a byte.
        let is_same := index > 0 and value.is_same(&run[index].input, &run[index - 1].input);
        out.byte(if is_same { 0 } else { 1 });
        if not is_same {
            plain.plain_write(out, &run[index].input)!;
        }
    }
};

/// Fills `run` and returns what stood around it, `.none` for bytes no player's build writes. The kind is read already.
pub const commands_read := fn(
    reader: *mut wire.Reader,
    run: *mut list.Fixed(Command($Input), RUN_MAX),
) -> ?Acknowledged {
    let snapshot := reader.unsigned();
    let behind := convert.round_nearest(f64, reader.bounded(1048576)) / VIEW_PARTS;
    let count := u64.(reader.byte());
    let first := reader.unsigned();
    if reader.is_broken or count == 0 or count > RUN_MAX or first > u64.maximum - RUN_MAX {
        return .none;
    }
    run.clear();
    for index in 0 .. count {
        let is_new := reader.bounded(1) == 1;
        if reader.is_broken or (index == 0 and not is_new) {
            return .none;
        }
        // Nothing of an input is kept outside it, so there is no memory to run out of.
        let input := if is_new {
            plain.plain_read(Input, reader, context.temporary).value()?
        } else {
            run[index - 1].input
        };
        _ = run.push(.{ tick = first + index, input });
    }
    return if reader.finish() { .some(.{ snapshot, behind }) } else { .none };
};

/// What two ends have to have alike: the fields that are sent, and how an input and an event lie in a message.
pub const schema_of := fn(E: type, Input: type, Event: type) -> u64 {
    let mut hasher := hash.Hasher.create(frame.schema_of(E));
    type_write(&mut hasher, Input);
    type_write(&mut hasher, Event);
    return hasher.finish();
};

const type_write := fn(hasher: *mut hash.Hasher, T: type)
limit depth 32
{
    let information := meta.type_info(T);
    hasher.write(information.name.bytes());
    if meta.generic(T) == Slice {
        type_write(hasher, T.Item);
        return;
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            for field in meta.fields(T) {
                hasher.write(field.name.bytes());
                type_write(hasher, field.type);
            }
        };
        case .union: {
            for variant in meta.variants(T) {
                hasher.write(variant.name.bytes());
                if variant.type != void {
                    type_write(hasher, variant.type);
                }
            }
        };
        case .enum: { hasher.write_word(meta.values(T).count); };
        case .array, .vector, .distinct: {
            hasher.write_word(meta.size_of(T));
            type_write(hasher, meta.part_types(T)[0]);
        };
        case _: { hasher.write_word(meta.size_of(T)); };
    }
};
