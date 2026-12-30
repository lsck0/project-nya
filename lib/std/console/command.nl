//! What makes a function a command: its tag, what is known of it, and how its arguments are read and it is called. All
//! of it is worked out while compiling, so the set of commands is a constant and each call is direct.
scope command;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const cli := scope "std/cli";
const error := scope "std/error";
const iter := scope "std/iter";
const line := scope "std/console/line";
const list := scope "std/list";
const map := scope "std/map";
const meta := scope "std/meta";
const names := scope "std/console/name";
const serde := scope "std/serde";
const shell := scope "std/console/shell";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";

/// How many parameters a command names one by one. One with more takes a struct, R-117, where each field has its default
/// and its own doc comment.
pub const PARAMETERS_MAX: u64 = 4;

/// What a command does to the program. It has no default, so every command states it, and a caller that may only read is
/// refused all others.
pub const Effect := enum u8 {
    reads;
    /// It changes the running program, and another command or a restart changes it back.
    changes;
    /// It ends the program or loses what nobody can bring back.
    destroys;
};

/// Who may run a command, each role holding what those before it hold.
pub const Role := enum u8 {
    everyone;
    subscriber;
    moderator;
    /// Runs the program for its owner: an agent, a colleague.
    operator;
    owner;
};

pub const Role.covers := fn(held: Role, wanted: Role) -> b8 {
    return meta.enum_value(held) >= meta.enum_value(wanted);
};

/// Tags a function as a command. Its parameters are its arguments, read as `std/cli` reads a program's: one with a
/// default may be left out, a last `Slice(*String)` takes the rest of the line, and one tagged `#cli.Flag` is a flag.
/// Or it takes one struct, whose fields are what `cli.parse` makes of them. A first parameter of `*mut Call` is no
/// argument but the call. What it returns is its answer, and an error it returns is the caller's to read.
///
/// ```nya
/// /// Puts monsters into the room.
/// #console.Command.{ effect = .changes }
/// const spawn := fn(kind: MonsterKind, count: u32 = 1) -> Result(u32, error.Error) { ... };
/// ```
pub const Command := struct {
    /// The function's own name where it is empty.
    #tag.Key
    name: String = "";
    effect: Effect;
    aliases: Slice(*String) = .{};
    role: Role = .owner;
    /// How long one caller waits until it runs again. Only a run that worked counts, and the owner never waits.
    cooldown: time.Duration = .{};
    /// The same for all callers together.
    cooldown_all: time.Duration = .{};
    /// Groups it in the help, the last part of its scope's path where it is empty.
    section: String = "";
    /// Left out of help, completion and the tools of an agent. It runs all the same.
    hidden: b8 = false;
    /// False for one that only the person at the program itself may run.
    is_remote: b8 = true;
    /// Whether an argument, by its parameter's name, holds a secret that no tag tells of, as a value does that is set for
    /// a variable. A line with one is logged without its words, and neither recalled nor recorded.
    is_secret: ?fn(parameter: String, value: String) -> b8 = .none;
};

pub const Command.check := fn(command: *Command, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let tag_span := meta.tag_span(target, Command).or(target.span);
    let name := if command.name.count > 0 { command.name } else { target.name };
    names.check(name, tag_span, &mut found);
    for alias in command.aliases {
        names.check(*alias, tag_span, &mut found);
    }
    if meta.documentation(target).count == 0 and not command.hidden {
        report(&mut found, target.span, f"`{name}` has no doc comment, which its help shows");
    }
    if meta.result(target) == noreturn {
        report(&mut found, target.span, "a command returns, since its caller waits for the answer");
    }
    let own := own_parameters(target);
    if own.count > PARAMETERS_MAX {
        report(
            &mut found,
            own[PARAMETERS_MAX].span,
            f"a command names at most {PARAMETERS_MAX} parameters, so `{name}` takes a struct of them",
        );
    }
    for parameter in own {
        if parameter.type == *mut calls.Call {
            report(&mut found, parameter.span, "the call is a command's first parameter");
        }
    }
    return found.items;
};

/// Two commands of one name fail the build at the second, whichever modules they stand in.
@check
const commands_check := fn(_: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let mut taken := list.DynamicArray(String).create(meta.arena());
    for entry in COMMANDS {
        let span := entry.target.span;
        names.take(
            if entry.tag.name.count > 0 { entry.tag.name } else { entry.target.name },
            span,
            &mut taken,
            &mut found,
        );
        for alias in entry.tag.aliases {
            names.take(*alias, span, &mut taken, &mut found);
        }
    }
    return found.items;
};

const report := fn(found: *mut meta.Diagnostic[], span: meta.Span, message: String) {
    names.push(found, meta.Diagnostic.error(span, message));
};

// What is known of a command at run time.

/// A parameter whose type knows its values, `T.candidates`, and only while the program runs.
pub const Completer := struct {
    parameter: String;
    offer: names.Offer;
};

/// One command as its tag and its function say, a constant.
pub const Information := struct {
    name: String;
    aliases: Slice(*String);
    documentation: String;
    section: String;
    effect: Effect;
    role: Role;
    cooldown: time.Duration;
    cooldown_all: time.Duration;
    hidden: b8;
    is_remote: b8;
    is_secret: ?fn(parameter: String, value: String) -> b8;
    /// Its arguments as `std/cli` describes them.
    form: cli.Form;
    completers: Slice(*Completer);
    site: meta.Location;
    /// Its place in `COMMANDS`.
    position: u64;
};

/// Whether these arguments may hold a secret, so that they are kept and shown nowhere.
pub const Information.takes_secret := fn(information: *Information, given: *Given) -> b8 {
    if information.form.parameters |> iter.any(fn(parameter) parameter.secret) {
        return true;
    }
    let .some(is_secret) := information.is_secret else {
        return false;
    };
    return switch *given {
        case .words(words): { words_secret(information, words, is_secret) };
        case .json(written): { members_secret(written, is_secret) };
    };
};

/// Each word goes to the positional parameter of its place, and the last of them takes all that are left as one line.
const words_secret := fn(
    information: *Information,
    words: Slice(*String),
    is_secret: fn(parameter: String, value: String) -> b8,
) -> b8 {
    let mut at: u64 = 0;
    for parameter in information.form.parameters {
        if parameter.place is .flag {
            continue;
        }
        if at >= words.count {
            return false;
        }
        if parameter.place is .verbatim {
            let .value(rest) := line.of_words(words[at..], context.temporary) else {
                return true;
            };
            return is_secret(parameter.name, rest);
        }
        // A flag before them moves the places, so nothing says which word is which.
        if text.starts_with(words[at], "-") or is_secret(parameter.name, words[at]) {
            return true;
        }
        at += 1;
    }
    return false;
};

/// What does not read counts as a secret.
const members_secret := fn(written: String, is_secret: fn(parameter: String, value: String) -> b8) -> b8 {
    let source := if text.trim(written).count > 0 { written } else { "{}" };
    let .value(members) := serde.json_parse(map.Map(String, serde.Raw), source.bytes(), context.temporary) else {
        return true;
    };
    for (name, raw) in members {
        let value := if let .value(word) := serde.json_parse(String, raw.text.bytes(), context.temporary) {
            word
        } else if let .value(words) := serde.json_parse(Slice(*String), raw.text.bytes(), context.temporary) {
            line.of_words(words, context.temporary).or(raw.text)
        } else {
            raw.text
        };
        if is_secret(*name, value) {
            return true;
        }
    }
    return false;
};

/// The arguments for a log or for another's eyes, `<redacted>` where they may hold a secret.
pub const Information.shown := fn(information: *Information, given: *Given) -> String {
    return switch *given {
        case .words(words): {
            if information.is_secret is .some(_) and information.takes_secret(given) {
                f"{information.name} {serde.REDACTED}"
            } else {
                information.form.shown(words)
            }
        };
        case .json(written): {
            if information.takes_secret(given) { serde.REDACTED } else { text.truncate(written, 1024) }
        };
    };
};

/// Whether a typed line may hold a secret. One that does not read, or whose command is none, counts as one that does: a
/// password typed in the wrong place looks like that.
pub const is_secret_line := fn(source: String) -> b8 {
    for statement in line.statements(source) {
        let .value(words) := line.split(statement.line, context.temporary) else {
            return true;
        };
        if words.items.count == 0 {
            continue;
        }
        let .some(information) := find(words.items[0]) else {
            return true;
        };
        if information.takes_secret(&.words(words.items[1..])) {
            return true;
        }
    }
    return false;
};

/// A bound line that `caller` may see: its commands without their secrets, `.none` where one is not the caller's to run.
pub const line_shown := fn(
    console: shell.Console,
    caller: *calls.Caller,
    source: String,
    memory: *mut arena.Arena,
) -> Result(?String, arena.OutOfMemory) {
    let mut out := text.Buffer.create(memory);
    for statement in line.statements(source) {
        let .value(words) := line.split(statement.line, memory) else {
            return .value(.none);
        };
        if words.items.count == 0 {
            continue;
        }
        let .some(information) := find(words.items[0]) else {
            return .value(.none);
        };
        if not console.allows(caller, .command(information)) {
            return .value(.none);
        }
        out.write(if out.view().count == 0 { "" } else { "; " })!;
        out.write(information.shown(&.words(words.items[1..])))!;
    }
    return .value(.some(out.view()));
};

pub const Information.is_named := fn(information: *Information, name: String) -> b8 {
    return information.name == name or information.aliases |> iter.any(fn[name](alias) *alias == name);
};

/// Every command of the program, in the order of their symbols.
const COMMANDS := meta.tagged(Command);

pub const INFORMATION: Slice(*Information) = informations();

/// A name that a command answers to: its own, or an alias.
const Named := struct {
    name: String;
    position: u64;
};

/// Every name and alias, in the order of the names, those of one name in the order of the commands: `find` is a binary
/// search over them, where it was a scan of every command.
const NAMED: Slice(*Named) = named_sorted();

pub const find := fn(name: String) -> ?*Information {
    let first := slice.partition_point(NAMED, fn[name](known) known.name.compare(&name) is .less);
    if first == NAMED.count or NAMED[first].name != name {
        return .none;
    }
    return .some(&INFORMATION[NAMED[first].position]);
};

const named_sorted := fn() -> Slice(*Named) {
    let mut found := list.DynamicArray(Named).create(meta.arena());
    for command in INFORMATION {
        names.push(&mut found, .{ name = command.name, position = command.position });
        for alias in command.aliases {
            names.push(&mut found, .{ name = *alias, position = command.position });
        }
    }
    slice.sort_by(found.items, fn(left, right) left.name.compare(&right.name) is .less);
    return found.items;
};

const informations := fn() -> Slice(*Information) {
    let mut found := list.DynamicArray(Information).create(meta.arena());
    unroll for (position, entry) in COMMANDS |> iter.enumerate() {
        let command := &entry.tag;
        let name := if command.name.count > 0 { command.name } else { entry.target.name };
        let documentation := meta.documentation(entry.target);
        names.push(
            &mut found,
            .{
                name,
                aliases = command.aliases,
                documentation,
                section = if command.section.count > 0 { command.section } else { module_of(
                    entry.target.location.file,
                ) },
                effect = command.effect,
                role = command.role,
                cooldown = command.cooldown,
                cooldown_all = command.cooldown_all,
                hidden = command.hidden,
                is_remote = command.is_remote,
                is_secret = command.is_secret,
                form = cli.form(Arguments(entry.target), name, documentation),
                completers = completers_of(Arguments(entry.target)),
                site = entry.target.location,
                position,
            },
        );
    }
    return found.items;
};

/// `http` of `std/http/router.nl`, and `rooms` of `src/rooms.nl`.
const module_of := fn(path: String) -> String {
    let whole := text.strip_suffix(path, ".nl").or(path);
    let .some((before, last)) := text.cut_last(whole, '/') else {
        return whole;
    };
    let (_, directory) := text.cut_last(before, '/').or(("", before));
    return if directory == "src" or directory == "std" { last } else { directory };
};

const completers_of := fn(T: type) -> Slice(*Completer) {
    let mut found := list.DynamicArray(Completer).create(meta.arena());
    unroll for field in meta.fields(T) {
        if let .some(offer) := completer_of(plain_type(field.type)) {
            names.push(&mut found, .{ parameter = field.name, offer });
        }
    }
    return found.items;
};

const plain_type := fn(T: type) -> type {
    return if meta.generic(T) == Option { meta.argument_types(T)[0] } else { T };
};

const completer_of := fn(T: type) -> ?names.Offer
requires meta.is_attached(T, "candidates")
{
    return .some(T.candidates);
};

const completer_of := fn(T: type) -> ?names.Offer
requires not meta.is_attached(T, "candidates")
{
    return .none;
};

// The arguments as one struct, which `std/cli` reads from words and `std/serde` from JSON.

const POSITIONAL: cli.Positional = .{};
const REST: cli.Positional = .{ verbatim = true };

const takes_call := fn(target: meta.Declaration) -> b8 {
    let parameters := meta.parameters(target);
    return parameters.count > 0 and parameters[0].type == *mut calls.Call;
};

const own_parameters := fn(target: meta.Declaration) -> Slice(*meta.FieldInfo) {
    let skipped: u64 = if takes_call(target) { 1 } else { 0 };
    return meta.parameters(target)[skipped..];
};

/// Whether the command takes its arguments as one struct of them.
const takes_struct := fn(target: meta.Declaration) -> b8 {
    let own := own_parameters(target);
    return own.count == 1 and names.is_record(own[0].type);
};

pub const Arguments := fn(target: meta.Declaration) -> type {
    let own := own_parameters(target);
    if takes_struct(target) {
        return own[0].type;
    }
    let mut fields := list.DynamicArray(meta.FieldInfo).create(meta.arena());
    for (index, parameter) in own |> iter.enumerate() {
        let mut tags := list.DynamicArray(meta.Any).create(meta.arena());
        for held in parameter.tags {
            names.push(&mut tags, *held);
        }
        if meta.tag_find(*parameter, cli.Flag) is .none and meta.tag_find(*parameter, cli.Positional) is .none {
            let is_rest := index + 1 == own.count and parameter.type == Slice(*String);
            names.push(&mut tags, meta.any(if is_rest { &REST } else { &POSITIONAL }));
        }
        // A field made while compiling has no default of its own, so one that may be left out is an option here and
        // `argument` puts the parameter's default in.
        let is_optional := parameter.default is .some(_) and meta.generic(parameter.type) != Option;
        let Held := if is_optional { Option(parameter.type) } else { parameter.type };
        names.push(&mut fields, meta.field_make(parameter.name, Held, tags.items));
    }
    return meta.struct_make(fields.items);
};

const ParameterType := fn(target: meta.Declaration, index: u64) -> type {
    return own_parameters(target)[index].type;
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    arguments: *Arguments(target),
) -> ParameterType(target, index)
requires takes_struct(target)
{
    return *arguments;
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    arguments: *Arguments(target),
) -> ParameterType(target, index)
requires not takes_struct(target) and own_parameters(target)[index].default is .none
{
    return meta.field_get(*arguments, meta.fields(Arguments(target))[index]);
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    arguments: *Arguments(target),
) -> ParameterType(target, index)
requires not takes_struct(target) and own_parameters(target)[index].default is .some(_)
{
    const PARAMETER := own_parameters(target)[index];
    if let .some(given) := meta.field_get(*arguments, meta.fields(Arguments(target))[index]) {
        return given;
    }
    return meta.constant(PARAMETER.type, PARAMETER.default!);
};

// Running one.

/// What a caller hands over: a line as a person writes it, or a name with its arguments as JSON.
pub const Input := union {
    @implicit
    line: String;
    tool: struct {
        name: String;
        /// One JSON object, empty for none.
        arguments: String;
    };
};

/// The words after the command's name, or the JSON.
pub const Given := union {
    words: Slice(*String);
    json: String;
};

pub const Stopped := union {
    /// The arguments do not read. The text a caller reads, with the usage line.
    usage: String;
    failed: error.Error;
};

/// Reads the arguments of the command at `position` and calls it. A comparison with each constant index becomes one
/// switch, and each arm is a direct call.
pub const run := fn(position: u64, given: Given, call: *mut calls.Call) -> Result(void, Stopped) {
    unroll for (index, entry) in COMMANDS |> iter.enumerate() {
        if index == position {
            let arguments := arguments_read(entry.target, position, given, call.memory)!;
            // The clause of a struct was asked while it was read, by `convert.checked`, and the function's own is asked in
            // `invoke`.
            const SPAN := f"console.{INFORMATION[index].name}";
            return @trace(SPAN) { invoke(entry.target, &arguments, call) };
        }
    }
    unreachable("a command's position is one of `INFORMATION`");
};

const arguments_read := fn(
    $target: meta.Declaration,
    position: u64,
    given: Given,
    memory: *mut arena.Arena,
) -> Result(Arguments(target), Stopped) {
    let form := &INFORMATION[position].form;
    switch given {
        case .words(words): {
            return switch form.read(Arguments(target), words) {
                case .value(arguments): { .value(arguments) };
                case .error(.usage(usage)): { .error(.usage(usage.message)) };
            };
        };
        case .json(written): {
            let source := if text.trim(written).count > 0 { written } else { "{}" };
            let read := serde.json_parse(
                Arguments(target),
                source.bytes(),
                memory,
                .{ source = "arguments", absent = .fill },
            );
            return switch read {
                case .value(arguments): { .value(arguments) };
                case .error(failure): { .error(.usage(f"{failure}\n{form.usage()}")) };
            };
        };
    }
};

/// The JSON Schema of the arguments of the command at `position`, an object.
pub const schema_write := fn(position: u64, out: *mut text.Buffer) -> Result(void, serde.Error) {
    unroll for (index, entry) in COMMANDS |> iter.enumerate() {
        if index == position {
            return serde.json_schema_write(
                Arguments(entry.target),
                out,
                .{ absent = .fill, is_object = true, pretty = false },
            );
        }
    }
    unreachable("a command's position is one of `INFORMATION`");
};

/// The value of one parameter of the function itself, the call or an argument.
const passed := fn(
    $target: meta.Declaration,
    $index: u64,
    _: *Arguments(target),
    call: *mut calls.Call,
) -> *mut calls.Call
requires takes_call(target) and index == 0
{
    return call;
};

const passed := fn(
    $target: meta.Declaration,
    $index: u64,
    given: *Arguments(target),
    _: *mut calls.Call,
) -> ParameterType(target, index - 1)
requires takes_call(target) and index > 0
{
    return argument(target, index - 1, given);
};

const passed := fn(
    $target: meta.Declaration,
    $index: u64,
    given: *Arguments(target),
    _: *mut calls.Call,
) -> ParameterType(target, index)
requires not takes_call(target)
{
    return argument(target, index, given);
};

/// What the function requires of its arguments, R-121, is asked before the call: a caller's word is answered, and never
/// traps the program.
const clause_check := fn($target: meta.Declaration, values: *$T, form: *cli.Form) -> Result(void, Stopped) {
    if let .some(broken) := meta.clause_broken(target, values) {
        return .error(.usage(f"`{form.name}` requires {broken}\n{form.usage()}"));
    }
};

const answer := fn(call: *mut calls.Call, answered: $T) -> Result(void, Stopped) {
    if let .error(failure) := calls.give(call, answered) {
        return .error(.failed(failure));
    }
};

// One declaration for each count of parameters, since no form of a call takes a list of arguments built while compiling.

const invoke := fn($target: meta.Declaration, _: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 0
{
    return answer(call, target());
};

const invoke := fn($target: meta.Declaration, given: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 1
{
    let values := (passed(target, 0, given, call),);
    clause_check(target, &values, &call.command.form)!;
    return answer(call, target(values.0));
};

const invoke := fn($target: meta.Declaration, given: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 2
{
    let values := (passed(target, 0, given, call), passed(target, 1, given, call));
    clause_check(target, &values, &call.command.form)!;
    return answer(call, target(values.0, values.1));
};

const invoke := fn($target: meta.Declaration, given: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 3
{
    let values := (passed(target, 0, given, call), passed(target, 1, given, call), passed(target, 2, given, call));
    clause_check(target, &values, &call.command.form)!;
    return answer(call, target(values.0, values.1, values.2));
};

const invoke := fn($target: meta.Declaration, given: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 4
{
    let values := (
        passed(target, 0, given, call),
        passed(target, 1, given, call),
        passed(target, 2, given, call),
        passed(target, 3, given, call),
    );
    clause_check(target, &values, &call.command.form)!;
    return answer(call, target(values.0, values.1, values.2, values.3));
};

const invoke := fn($target: meta.Declaration, given: *Arguments(target), call: *mut calls.Call) -> Result(void, Stopped)
requires meta.parameters(target).count == 5
{
    let values := (
        passed(target, 0, given, call),
        passed(target, 1, given, call),
        passed(target, 2, given, call),
        passed(target, 3, given, call),
        passed(target, 4, given, call),
    );
    clause_check(target, &values, &call.command.form)!;
    return answer(call, target(values.0, values.1, values.2, values.3, values.4));
};
