//! One run of a command as the command sees it: who asked, where its answer goes, and how it waits.
scope call;

const arena := scope "std/arena";
const commands := scope "std/console/command";
const error := scope "std/error";
const file := scope "std/file";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const meta := scope "std/meta";
const paths := scope "std/path";
const serde := scope "std/serde";
const .{ Serializable } := scope "std/serde";
const shell := scope "std/console/shell";
const text := scope "std/text";

pub const ATTACHMENTS_MAX: u64 = 4;
/// Of each word that says who a caller is.
pub const CALLER_BYTES_MAX: u64 = 256;
/// The file name that no command of a console reads or writes, `std/control`'s token.
pub const TOKEN_SUFFIX := ".control-token";

/// What Windows takes for a device, whatever stands behind a dot.
const DEVICES: Slice(*String) = .{ "con", "prn", "aux", "nul", "com", "lpt", "conin", "conout" };

/// Where a command comes from.
pub const Origin := enum u8 {
    terminal;
    /// The program's own window.
    overlay;
    script;
    /// A condition the program bound a line to. The line of a key comes from whoever pressed it.
    binding;
    /// `std/control`, a program of the same user.
    control;
    /// `std/mcp`.
    agent;
    chat;
    plugin;
};

/// Whether whoever asked is somewhere else than at the program.
pub const Origin.is_remote := fn(origin: Origin) -> b8 {
    return switch origin {
        case .terminal, .overlay, .script, .binding: { false };
        case .control, .agent, .chat, .plugin: { true };
    };
};

/// Who runs a command. The surface the command came through fills it in from what it checked, never from what the peer
/// says of itself. The default may do nothing to the program.
pub const Caller := struct {
    origin: Origin;
    role: commands.Role = .everyone;
    /// The most a command of this caller does.
    effect_most: commands.Effect = .reads;
    /// Stays the same for one person, whatever they come through, and counts the cooldowns.
    id: String = "";
    /// Which connection of that person's it is. What is said for a caller, followed or shared out goes by it.
    session: u64 = 0;
    /// For the log and for a person to read.
    name: String = "";
    /// Where the answer goes, a chat's channel.
    channel: String = "";
    /// What stands before a command there, `!`, for the usage line.
    prefix: String = "";
};

/// The person at the program itself, who may do everything.
pub const Caller.LOCAL: Caller = .{ origin = .terminal, role = .owner, effect_most = .destroys, name = "local" };

/// Whether it is the person at the program, whose surfaces, scripts and bindings count as one.
pub const Caller.is_program := fn(caller: *Caller) -> b8 {
    return caller.role is .owner and not caller.origin.is_remote();
};

/// Its strings copied into `memory`, each cut at `CALLER_BYTES_MAX`.
pub const Caller.copy := fn(caller: *Caller, memory: *mut arena.Arena) -> Result(Caller, arena.OutOfMemory) {
    let mut copied := *caller;
    copied.id = arena.print(memory, text.truncate(caller.id, CALLER_BYTES_MAX))!;
    copied.name = arena.print(memory, text.truncate(caller.name, CALLER_BYTES_MAX))!;
    copied.channel = arena.print(memory, text.truncate(caller.channel, CALLER_BYTES_MAX))!;
    copied.prefix = arena.print(memory, text.truncate(caller.prefix, CALLER_BYTES_MAX))!;
    return .value(copied);
};

/// A person somewhere, as a chat names one: `@ada` or `<@1234>`, or the bare name or number.
pub const Person := struct {
    /// The name or the number alone.
    name: String;
    is_id: b8 = false;
};

pub const Person.parse := fn(source: String) -> Result(Person, union { no_person; }) {
    if let .some(rest) := text.strip_prefix(source, "<@") {
        let whole := text.strip_prefix(rest, "!").or(rest);
        let digits: String = text.strip_suffix(whole, ">").or_error(.no_person)!;
        let is_number := digits.bytes() |> iter.all(fn(byte) text.is_digit(*byte));
        if digits.count == 0 or not is_number {
            return .error(.no_person);
        }
        return .value(.{ name = digits, is_id = true });
    }
    let name := text.strip_prefix(source, "@").or(source);
    if name.count == 0 {
        return .error(.no_person);
    }
    return .value(.{ name });
};

pub const Person.format := fn(person: *Person, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(if person.is_id { f"<@{person.name}>" } else { f"@{person.name}" })!;
};

/// A file a command made for its caller, as a picture of the screen.
pub const Attachment := struct {
    path: String = "";
    media_type: String = "";
};

/// What a command does that cannot answer yet: it waits for a frame, for a job, for a person.
pub const Hold := struct {
    /// Runs once a tick, from the next one on, until it answers true. What it writes to `call.out` is the answer.
    step: fn(state: ?meta.Any, call: *mut Call) -> Result(b8, error.Error);
    /// It lives as long as the hold: `call.memory` does.
    state: ?meta.Any = .none;
    /// The run fails once so many ticks went by. For any caller but the person at the program it is `HELD_TICKS_MAX` at
    /// most.
    ticks_max: u64 = 600;
};

pub const Call := struct {
    console: shell.Console;
    caller: *Caller;
    command: *commands.Information;
    /// Lives as long as the answer.
    memory: *mut arena.Arena;
    /// The answer as text. It ends with a line's end or without, and the console puts the last one.
    out: *mut io.Writer;
    /// The answer as JSON, empty for none.
    data: String = "";
    attachments: list.Fixed(Attachment, ATTACHMENTS_MAX) = .{};
    held: ?Hold = .none;
};

/// What the program gave the console to work on with `Console.offer`: `call.offered(http.Maintenance)!`.
pub const Call.offered := fn(call: *mut Call, T: type) -> Result(*mut T, error.Error) {
    let .some(value) := call.console.offered(T) else {
        return .error(error.create(.not_offered, f"this program offers the console no {meta.type_info(T).name}"));
    };
    return .value(value);
};

/// The path of a file a command reads for its caller. The person at the program names any. A remote caller names a file
/// in the console's own directory, so a console that is open to others is no way into the disk. Nobody names the token
/// of `std/control`.
pub const Call.path := fn(call: *mut Call, name: String) -> Result(String, error.Error) {
    if text.find_with(name, TOKEN_SUFFIX, .{ ignore_ascii_case = true }) is .some(_) {
        return .error(error.create(.no_file_name, "this file is not a console's to open"));
    }
    if not call.caller.origin.is_remote() {
        return .value(name);
    }
    let directory := call.console.directory();
    if directory.count == 0 {
        return .error(error.create(.no_directory, "this console has no directory for the files of remote callers"));
    }
    if not is_file_name(name) {
        return .error(error.create(.no_file_name, "a file is named by letters, digits, `_`, `-` and `.` alone"));
    }
    return .value(paths.join(call.memory, directory, name)!);
};

/// The path of a file a command writes. A remote caller makes a new one and replaces none.
pub const Call.path_new := fn(call: *mut Call, name: String) -> Result(String, error.Error) {
    let path := call.path(name)!;
    if call.caller.origin.is_remote() and file.exists(path)! {
        return .error(error.create(.file_exists, "there is a file of this name already"));
    }
    return .value(path);
};

const is_file_name := fn(name: String) -> b8 {
    let is_plain := name.bytes()
        |> iter.all(fn(byte) text.is_letter_or_digit(*byte) or *byte == '_' or *byte == '-' or *byte == '.');
    if name.count == 0 or name.count > 128 or not is_plain {
        return false;
    }
    if text.starts_with(name, ".") or text.strip_suffix(name, ".") is .some(_) {
        return false;
    }
    let (stem, _) := text.cut(name, '.').or((name, ""));
    return not (
            DEVICES
            |> iter.any(
                fn[stem](device) {
                    let rest := text.strip_prefix_with(stem, *device, .{ ignore_ascii_case = true });
                    if let .some(number) := rest { number.count <= 1 } else { false }
                },
            )
    );
};

/// Hands the caller a file with the answer. `path` is one `Call.path_new` gave.
pub const Call.attach := fn(call: *mut Call, path: String, media_type: String) -> Result(void, error.Error) {
    if call.attachments.push(.{ path, media_type }) is .error(_) {
        return .error(error.create(.too_many_attachments, f"an answer has at most {ATTACHMENTS_MAX} files"));
    }
};

/// Lets the command return now and answer later. Commands of one script wait for each other, and no others do.
pub const Call.hold := fn(call: *mut Call, held: Hold)
requires held.ticks_max > 0
{
    call.held = .some(held);
};

// What a command returns is its answer: nothing, an error, a text, or a value that is shown as text and, where a
// document can hold it, goes to a program as JSON.

pub const give := fn(_: *mut Call, _: void) -> Result(void, error.Error) {};

pub const give := fn(call: *mut Call, answered: Result($T, $E)) -> Result(void, error.Error) {
    let value := answered!;
    return give(call, value);
};

pub const give := fn(call: *mut Call, answered: String) -> Result(void, error.Error) {
    call.out.write(answered)!;
};

pub const give := fn(call: *mut Call, answered: $T) -> Result(void, error.Error)
requires T != void and T != String and meta.generic(T) != Result
{
    text_give(call, &answered)!;
    data_give(call, &answered)!;
};

const text_give := fn(call: *mut Call, answered: *$T) -> Result(void, error.Error)
requires T: Formattable
{
    call.out.write(f"{*answered}")!;
};

/// The debug form shows a `#secret` part as `<redacted>`.
const text_give := fn(call: *mut Call, answered: *$T) -> Result(void, error.Error)
requires not T: Formattable
{
    call.out.write(f"{*answered:?}")!;
};

const data_give := fn(call: *mut Call, answered: *$T) -> Result(void, error.Error)
requires T: Serializable
{
    call.data_set(answered)!;
};

/// The answer for a program, beside the text a command wrote for a person.
pub const Call.data_set := fn(call: *mut Call, answered: *$T) -> Result(void, error.Error)
requires T: Serializable
{
    let mut written := text.Buffer.create(call.memory);
    serde.json_write(&mut written, *answered, .{}, .redact)!;
    call.data = written.view();
};

const data_give := fn(_: *mut Call, _: *$T) -> Result(void, error.Error)
requires not T: Serializable
{};
