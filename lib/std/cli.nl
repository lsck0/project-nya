//! Command lines read into a struct, R-178 and R-423 to R-428. The struct says most of it: a field is a flag, its type
//! says what the flag takes, its default whether it may be left out, a union field is the subcommands, and the `///`
//! lines are the help. A tag adds only what a type cannot say.
//!
//! `-name value` sets a flag, `+name` a boolean, and `-/name value` is checked and then ignored. A sign starts a flag
//! only before a letter, so `-5` is a value, and nothing after `--` is a flag.
scope cli;

const .{
    arena,
    convert,
    crash,
    environment,
    error,
    io,
    iter,
    list,
    log,
    math,
    meta,
    process,
    random,
    sim,
    terminal,
    text,
    trace,
} := scope "std";
const .{ secret } := scope "std/text";

const REDACTED := "<redacted>";

// The tags.

/// Tags the struct or union a program is read into.
pub const Program := struct {
    /// The name help, usage lines and scripts use, the executable's when empty.
    name: String = "";
    /// `-version` stands only where this does.
    version: String = "";
    author: String = "";
    /// Printed below the full help, for examples.
    after_help: String = "";
};

/// Tags a field, or a variant of a `#cli.OneOf` union.
pub const Flag := struct {
    /// The name on the line where the field's own will not do, `type` or `limit`.
    name: String = "";
    aliases: Slice(*String) = .{};
    /// The environment variable that gives the value when the line does not.
    environment: String = "";
    /// What help calls the value, the type's name when empty.
    value: String = "";
    /// What `+name` stands for on a flag that is no boolean, `+color` for `-color always`.
    plus: ?String = .none;
    /// Splits one word into the elements of a slice.
    delimiter: ?char = .none;
    hint: Hint = .automatic;
    /// The heading help lists the flag under.
    section: String = "";
    hidden: b8 = false;
};

/// What a shell offers for a value.
pub const Hint := union {
    /// An enum's values, file names for a `String` and nothing for any other type.
    automatic;
    nothing;
    files;
    directories;
    /// File names that match a glob, `*.nl`.
    pattern: String;
    programs;
    users;
    hosts;
};

/// Tags a field taken by its place on the line. A slice takes every word left.
pub const Positional := struct {
    /// Whether every word from this one on is a value, flags included, as a program that runs another needs.
    verbatim: b8 = false;
};

/// Tags the slice that takes the words after `--`.
pub const Trailing := struct {};

/// Tags an integer that every `+name` adds one to.
pub const Counted := struct {};

/// Tags a struct field whose fields are flags of the struct around it. An optional one is all or nothing: once one of
/// its flags is given, those it requires are required.
pub const Flatten := struct {
    section: String = "";
};

/// Tags a union field whose variants are flags of which a line takes one.
pub const OneOf := struct {};

/// Tags a variant that is a subcommand.
pub const Command := struct {
    name: String = "";
    aliases: Slice(*String) = .{};
    section: String = "";
    hidden: b8 = false;
};

/// Tags the variant, a `Slice(*String)`, that takes a command no other variant names and every word after it.
pub const External := struct {};

// The parser.

pub const UsageKind := enum {
    /// A flag, command or argument the program does not have.
    unknown;
    /// A flag, argument or command left out.
    missing;
    /// A value its type does not read.
    value;
    /// Two flags that exclude each other.
    conflict;
    /// What the program itself rejects, by `cli.invalid` or by the `requires` of a struct the line is read into.
    invalid;
};

pub const Usage := struct {
    kind: UsageKind;
    /// The flag as a line writes it, `-count`, or the name of the argument or command. Empty where a command is missing
    /// or a struct's `requires` is broken, which no one flag is to blame for.
    flag: String;
    /// The index of the argument at fault, `.none` for one that is missing or came from the environment.
    argument: ?u64;
    /// What is wrong, the line with that argument underlined, the closest name where one was misspelt, and the usage
    /// line, each on lines of its own. A `#secret` value reads `<redacted>`.
    message: String;
};

pub const Usage.exit_code: u8 = 64;

pub const Usage.format := fn(usage: *Usage, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(usage.message)!;
};

/// A field of this type gives a program the flags below, `diagnostics: cli.Diagnostics = .{};`, in the program's
/// struct, a command's or one they share. It needs no tag. `parse` puts them into effect, and `parse_from` only reads
/// them.
pub const Diagnostics := struct {
    /// What to log, as `NYA_LOG` says it: a level, and others for single modules, `info,net=debug`.
    #Flag.{ value = "levels" }
    log: ?String;
    /// Write every span to this file, a trace Perfetto opens.
    #Flag.{ value = "path", hint = .files }
    trace_file: ?String;
    /// Repeat the random draws of the run that had this seed. A crash report and the log name it.
    #Flag.{ value = "seed" }
    seed: ?random.Seed;
    /// Run again what this recording holds, in place of what the system answers. Not with `-trace_file`.
    #Flag.{ value = "path", hint = .files }
    replay: ?String;
};

/// Reads the program's own arguments and starts what `Diagnostics` asks for. A usage error is printed to standard error
/// and exits 64.
pub const parse := fn(T: type) -> T {
    switch line_parse(T, context.environment.arguments) {
        case .value((options, reading)): {
            // Before anything can fail, so a report always has it.
            crash.note("command line", command_line());
            if let .some(diagnostics) := reading.diagnostics {
                observers_start(&diagnostics);
            }
            log.debug("started", .{ command_line = command_line() });
            // A recording brings its own generator.
            if let .some(diagnostics) := reading.diagnostics and diagnostics.replay is .none {
                random_seed(diagnostics.seed);
            }
            return options;
        };
        case .error(.usage(usage)): {
            log.debug("usage error", .{ kind = usage.kind, flag = usage.flag });
            exit(usage);
        };
    }
};

/// Depends on `arguments` and `context.environment` alone, so a line replays in a test. `-help`, `-version` and
/// `-completions` print and exit 0 from here too. Text fields are views of the arguments; slices live in
/// `context.allocator`.
pub const parse_from := fn(T: type, arguments: Slice(*String)) -> Result(T, union { usage: Usage; }) {
    let (options, _) := line_parse(T, arguments)!;
    return .value(options);
};

const line_parse := fn(T: type, arguments: Slice(*String)) -> Result((T, *Reading), union { usage: Usage; }) {
    const ROOT := program_describe(T);
    let reading := kept(context.allocator.push(Reading));
    *reading = reading_make(line_start(&ROOT), arguments);
    line_read(reading)!;
    let options := payload_read(T, reading, 0)!;
    context.cli.command_line = command_line_make(reading);
    return .value((options, reading));
};

const observers_start := fn(diagnostics: *Diagnostics) {
    if let .some(levels) := diagnostics.log and let .error(reason) := context.logger.levels.set(levels) {
        exit(invalid(diagnostics, .log, f"does not read: {reason:?}"));
    }
    if diagnostics.replay is .some(_) and diagnostics.trace_file is .some(_) {
        exit(invalid(diagnostics, .trace_file, "cannot be written in a replay, which reaches no file"));
    }
    if let .some(path) := diagnostics.trace_file and let .error(reason) := trace.capture_start(path) {
        exit(invalid(diagnostics, .trace_file, f"cannot be written: {reason:?}"));
    }
    // Last, so that what the flags above open is no part of the replay.
    if let .some(path) := diagnostics.replay and let .error(reason) := sim.replay_start(path) {
        exit(invalid(diagnostics, .replay, f"cannot be replayed: {reason:?}"));
    }
};

/// Without the flag the generator stays as the program started with it. The store lasts for the thread, and threads
/// started from here on split their streams from it.
const random_seed := fn(wanted: ?random.Seed) {
    if let .some(seed) := wanted {
        context.random = random.create(.{ seed_words = seed.words });
    }
    let seed := random.Seed.{ words = context.random.seed };
    crash.note("seed", f"{seed}");
    log.debug("random draws seeded", .{ seed });
};

/// Where a field's value came from.
pub const Source := union {
    default;
    /// The variable that gave it.
    environment: String;
    /// The index of the argument that gave it, the last one of several.
    line: u64;
};

/// One field of parsed options as the user wrote it.
pub const Value := struct {
    flag: String;
    /// The words that gave it, else the default, empty where there is none or it is too long for help. A `#secret`
    /// value reads `<redacted>`.
    written: String;
    source: Source;
};

/// `-count 3 (argument 2)`, `-scale 5 (environment SCALE)`, `-name "nya" (default)`.
pub const Value.format := fn(value: *Value, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let origin := switch value.source {
        case .default: { "default" };
        case .environment(variable): { f"environment {variable}" };
        case .line(argument): { f"argument {argument}" };
    };
    out.write(value.flag)!;
    if value.written.count > 0 {
        out.write(f" {value.written}")!;
    }
    out.write(f" ({origin})")!;
};

/// Every field of the last parse of a `T`, in declaration order, `for value in cli.values(&options) { ... }`.
pub const values := fn(_: *$T) -> Slice(*Value) {
    return record_find(meta.type_info(T).name).values;
};

pub const source := fn(options: *$T, field: meta.Field(T)) -> Source {
    return values(options)[meta.enum_value(field)].source;
};

/// Whether the line or the environment gave `field`, equal to its default or not.
pub const given := fn(options: *$T, field: meta.Field(T)) -> b8 {
    return not (source(options, field) is .default);
};

/// The last parsed line, ready for a shell: the variables it read, the program and its arguments, `#secret` ones as
/// `<redacted>`. Empty before the first parse. A crash report holds it as the note `command line`.
pub const command_line := fn() -> String {
    return context.cli.command_line;
};

/// The usage error for a rule the types do not state, `cli.exit(cli.invalid(&options, .until, "is before -since"))`.
pub const invalid := fn(options: *$T, field: meta.Field(T), message: String) -> Usage {
    let value := &values(options)[meta.enum_value(field)];
    return value_invalid(record_find(meta.type_info(T).name).reading, value, message);
};

const value_invalid := fn(reading: *Reading, value: *Value, message: String) -> Usage {
    let argument: ?u64 = if let .line(index) := value.source { .some(index) } else { .none };
    return usage_make(reading, .invalid, value.flag, argument, f"`{value.flag}` {message}", .none);
};

/// Prints a usage error to standard error and exits 64.
pub const exit := fn(usage: Usage) -> noreturn {
    let label := styled("error:", .wrong, terminal.color(.error_output));
    io.eprint(f"{label} {usage.message}");
    process.exit(Usage.exit_code);
};

/// The full help, in `context.temporary`.
pub const help := fn(T: type) -> String {
    const ROOT := program_describe(T);
    return help_text(&line_start(&ROOT), .full, false);
};

/// The manual page of the program and every command, in roff, for a build to install.
pub const manual := fn(T: type) -> String {
    const ROOT := program_describe(T);
    return manual_text(&line_start(&ROOT));
};

pub const Shell := enum {
    bash;
    zsh;
    nushell;
};

/// What `-completions` prints.
pub const completions := fn(T: type, shell: Shell) -> String {
    const ROOT := program_describe(T);
    return completions_text(&line_start(&ROOT), shell);
};

/// The arguments of one command, made while compiling, for a program that reads commands of its own from a line: a
/// console, a chat, a script. Nothing in it prints, ends the program, reads the environment or writes `context.cli`,
/// and `-help`, `-version` and `-completions` are flags only where the struct declares them. Its words may come from a
/// stranger: none makes it trap, unless a `parse` the struct's own types attach does. What it returns lives in
/// `context.temporary`, and takes memory by the length of the line, which the caller bounds.
pub const Form := struct {
    name: String;
    documentation: String;
    parameters: Slice(*Parameter);
    node: Node;
    type_name: String;
};

/// The form of a command whose arguments are the fields of `T`, or that takes none, `void`.
///
///     const SPAWN := cli.form(SpawnArguments, "spawn", "Put a monster into the world.");
///     let arguments := SPAWN.read(SpawnArguments, words)!;
pub const form := fn(T: type, name: String, documentation: String) -> Form {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    type_check(T, .{}, &mut found);
    if not is_name(name) {
        unreachable(f"`{name}` is no name for a command: letters, digits, `_`, `-` and `.`, no sign first");
    }
    if found.items.count > 0 {
        unreachable(f"the arguments of `{name}` use a name twice or one no line can hold, or a word could mean two");
    }
    let node := payload_describe(T, .{ name, documentation });
    return .{ name, documentation, parameters = node.parameters, node, type_name = meta.type_info(T).name };
};

/// Reads the words after the command's name. `T` is the type the form was made from. Text fields are views of `words`.
pub const Form.read := fn(command: *Form, T: type, words: Slice(*String)) -> Result(T, union { usage: Usage; })
requires command.type_name == meta.type_info(T).name
{
    with context.allocator = context.temporary {
        let mut reading := command.reading_start(words);
        line_scan(&mut reading)!;
        line_check(&reading)!;
        return payload_read(T, &mut reading, 0);
    }
};

/// The usage error for a rule the types do not state, about a field of what `read` made of `words`. `cli.invalid` is
/// for what `cli.parse` read, as `cli.values` and `cli.source` are.
pub const Form.invalid := fn(
    command: *Form,
    T: type,
    words: Slice(*String),
    wanted: meta.Field(T),
    message: String,
) -> Usage
requires command.type_name == meta.type_info(T).name
{
    with context.allocator = context.temporary {
        let mut reading := command.reading_start(words);
        if let .error(.usage(usage)) := line_scan(&mut reading) {
            return usage;
        }
        unroll for field in meta.fields(T) {
            if field.name == enum_name(wanted) {
                const INNER := inner_type(field.type);
                const ROLE := field_role(field, INNER);
                let name := name_pick(meta.tag_find(field, Flag).or(.{}).name, field.name);
                let value := value_describe(&reading, 0, name, ROLE);
                return value_invalid(&reading, &value, message);
            }
        }
        unreachable("a field of the form's struct was not found");
    }
};

/// `usage: spawn [-count <u32>] <kind>`, without a line break.
pub const Form.usage := fn(command: *Form) -> String {
    with context.allocator = context.temporary {
        return text.trim(usage_line(&command.line_start()));
    }
};

pub const Form.help := fn(command: *Form) -> String {
    with context.allocator = context.temporary {
        return help_text(&command.line_start(), .full, false);
    }
};

/// The command and `words` on one line for a log, `#secret` values as `<redacted>` and control characters escaped.
/// Where a form with secrets stops reading at a mistake, all that follows is hidden, since any of it may be one.
pub const Form.shown := fn(command: *Form, words: Slice(*String)) -> String {
    with context.allocator = context.temporary {
        let mut reading := command.reading_start(words);
        let mut read_count := words.count;
        if let .error(.usage(usage)) := line_scan(&mut reading) and has_secret(&command.node) {
            // A flag that lacks its value is known, while an unknown word may be a secret in the wrong place.
            let at := usage.argument.or(0);
            read_count = if usage.kind == .unknown { at } else { at + 1 };
        }
        let mut parts: String[] = .{};
        push(&mut parts, command.name);
        for index in 0 .. words.count {
            push(&mut parts, if index < read_count { argument_shown(&reading, index) } else { REDACTED });
        }
        return joined(parts.items, " ");
    }
};

const Form.line_start := fn(command: *Form) -> Line {
    let mut line: Line = .{ program = command.name, path = command.name, is_form = true };
    push(&mut line.nodes, &command.node);
    return line;
};

const Form.reading_start := fn(command: *Form, words: Slice(*String)) -> Reading {
    return reading_make(command.line_start(), words);
};

const has_secret := fn(node: *Node) -> b8
limit depth 64
{
    return node.parameters
        |> iter.any(fn(parameter) parameter.secret)
        or node.commands
        |> iter.any(fn(command) has_secret(command));
};

#context.Field.{ name = "cli" }
const Parsed := struct {
    command_line: String = "";
    records: Record[] = .{};
};

/// The last parse of one struct type.
const Record := struct {
    type_name: String;
    /// In the order of the fields.
    values: Slice(*Value);
    reading: *Reading;
};

const record_find := fn(type_name: String) -> *Record {
    for record in context.cli.records {
        if record.type_name == type_name {
            return record;
        }
    }
    unreachable(f"no `{type_name}` was parsed from a command line on this thread");
};

const record_keep := fn(record: Record) {
    for held in context.cli.records {
        if held.type_name == record.type_name {
            *held = record;
            return;
        }
    }
    push(&mut context.cli.records, record);
};

// What a type declares, derived at compile time.

const Node := struct {
    name: String;
    aliases: Slice(*String) = .{};
    documentation: String;
    section: String = "";
    hidden: b8 = false;
    /// Whether this is the `#cli.External` variant.
    external: b8 = false;
    parameters: Slice(*Parameter) = .{};
    commands: Slice(*Node) = .{};
    command_required: b8 = false;
    program: Program = .{};
};

pub const ParameterKind := enum {
    /// `-name` alone, of the parser's own flags.
    bare;
    boolean;
    counter;
    value;
};

pub const Place := enum {
    flag;
    positional;
    /// A positional that takes the rest of the line as it stands.
    verbatim;
    trailing;
};

/// One value of an enum.
pub const Choice := struct {
    name: String;
    documentation: String;
};

/// A flag or a positional, as its field declares it.
pub const Parameter := struct {
    name: String;
    aliases: Slice(*String) = .{};
    documentation: String;
    kind: ParameterKind = .value;
    place: Place = .flag;
    required: b8 = false;
    repeated: b8 = false;
    /// The words one use takes.
    count: u64 = 1;
    /// The value as help writes it.
    expected: String = "";
    choices: Slice(*Choice) = .{};
    environment: String = "";
    /// The default as help writes it, empty without one.
    default_text: String = "";
    plus: ?String = .none;
    delimiter: ?char = .none;
    hint: Hint = .nothing;
    section: String = "";
    hidden: b8 = false;
    secret: b8 = false;
    /// The optional flattened structs around the field, the innermost last.
    bundles: Slice(*String) = .{};
    /// The `#cli.OneOf` field this is an alternative of, empty for any other.
    alternative_of: String = "";
    alternative_required: b8 = false;
};

/// How a field reaches the line. A compile time parameter, so each field takes the overload its role names.
const Role := enum {
    value;
    counter;
    flatten;
    one_of;
    command;
};

const HELP: Parameter = .{
    name = "help",
    aliases = .{ "h" },
    documentation = "Print this help and exit, `-h` in short.",
    kind = .bare,
};
const VERSION: Parameter = .{ name = "version", documentation = "Print the version and exit.", kind = .bare };
const COMPLETIONS: Parameter = .{
    name = "completions",
    documentation = "Print a shell's completion script and exit.",
    expected = "bash|zsh|nushell",
    choices = choices_describe(Shell),
};

const is_flattened := fn(field: $F, inner: type) -> b8 {
    return inner == Diagnostics or meta.tag_find(field, Flatten) is .some(_);
};

const field_role := fn(field: $F, inner: type) -> Role {
    if meta.tag_find(field, Counted) is .some(_) {
        return .counter;
    }
    if is_flattened(field, inner) {
        return .flatten;
    }
    if meta.tag_find(field, OneOf) is .some(_) {
        return .one_of;
    }
    return if meta.kind(inner) is .union { .command } else { .value };
};

/// `T` of a `?T`, and any other type itself.
const inner_type := fn(F: type) -> type {
    return if meta.generic(F) == Option { meta.argument_types(F)[0] } else { F };
};

const program_describe := fn(T: type) -> Node {
    let mut node := payload_describe(T, .{ name = "", documentation = meta.documentation(T) });
    if let .some(program) := meta.tag_find(T, Program) {
        node.program = program;
        node.name = program.name;
    }
    return node;
};

const payload_describe := fn(T: type, head: Node) -> Node
requires T: Structure and T != Slice(*String)
{
    let mut parameters := list.DynamicArray(Parameter).create(meta.arena());
    let mut node := head;
    fields_describe(T, &mut node, &mut parameters, .{}, "", false);
    node.parameters = parameters.items;
    return node;
};

const payload_describe := fn(T: type, head: Node) -> Node
requires meta.kind(T) is .union
{
    let mut node := head;
    node.commands = commands_describe(T);
    node.command_required = true;
    return node;
};

/// A variant without a payload is a command without flags, and the external one describes nothing.
const payload_describe := fn(T: type, head: Node) -> Node
requires (T == void or T == Slice(*String))
{
    return head;
};

const commands_describe := fn(U: type) -> Slice(*Node) {
    let mut commands := list.DynamicArray(Node).create(meta.arena());
    unroll for variant in meta.variants(U) {
        let tag := meta.tag_find(variant, Command).or(.{});
        let head: Node = .{
            name = name_pick(tag.name, variant.name),
            aliases = tag.aliases,
            documentation = meta.documentation(variant),
            section = tag.section,
            hidden = tag.hidden,
            external = meta.tag_find(variant, External) is .some(_),
        };
        push(&mut commands, payload_describe(variant.type, head));
    }
    return commands.items;
};

const name_pick := fn(tagged: String, declared: String) -> String {
    return if tagged.count > 0 { tagged } else { declared };
};

const fields_describe := fn(
    T: type,
    node: *mut Node,
    parameters: *mut Parameter[],
    bundles: Slice(*String),
    section: String,
    is_secret: b8,
) {
    unroll for field in meta.fields(T) {
        const INNER := inner_type(field.type);
        const ROLE := field_role(field, INNER);
        let flag := meta.tag_find(field, Flag).or(.{});
        let mut parameter := parameter_describe(flag, field.name, meta.documentation(field));
        parameter.required = meta.generic(field.type) != Option;
        // One secret field of a struct laid out here, or one variant of a union, does not hide the flags beside it.
        let is_whole := ROLE != .flatten and ROLE != .one_of;
        parameter.secret = is_secret
            or meta.tag_find(field, secret) is .some(_)
            or meta.tag_find(INNER, secret) is .some(_)
            or (is_whole and meta.holds_secret(INNER));
        parameter.bundles = bundles;
        if let .some(written) := meta.tag_find(field, Flatten) {
            parameter.section = written.section;
        }
        parameter.section = name_pick(parameter.section, if INNER == Diagnostics { "diagnostics" } else { section });
        if let .some(positional) := meta.tag_find(field, Positional) {
            parameter.place = if positional.verbatim { .verbatim } else { .positional };
        }
        if meta.tag_find(field, Trailing) is .some(_) {
            parameter.place = .trailing;
        }
        if let .some(value) := meta.field_default(field) {
            parameter.required = false;
            parameter.default_text = default_describe(&value);
        }
        field_describe(ROLE, INNER, node, parameters, parameter);
    }
};

const parameter_describe := fn(flag: Flag, name: String, documentation: String) -> Parameter {
    return .{
        name = name_pick(flag.name, name),
        aliases = flag.aliases,
        documentation,
        environment = flag.environment,
        expected = flag.value,
        plus = flag.plus,
        delimiter = flag.delimiter,
        hint = flag.hint,
        section = flag.section,
        hidden = flag.hidden,
    };
};

const field_describe := fn($role: Role, F: type, _: *mut Node, parameters: *mut Parameter[], parameter: Parameter)
requires role == .value
{
    let empty: ?F = .none;
    push(parameters, shape_describe(&empty, parameter));
};

const field_describe := fn($role: Role, F: type, _: *mut Node, parameters: *mut Parameter[], parameter: Parameter)
requires role == .counter and F: Integer
{
    let mut counter := parameter;
    counter.kind = .counter;
    counter.expected = name_pick(parameter.expected, "count");
    push(parameters, counter);
};

const field_describe := fn($role: Role, F: type, node: *mut Node, parameters: *mut Parameter[], parameter: Parameter)
requires role == .flatten
{
    let mut bundles := copied(parameter.bundles, meta.arena());
    if not parameter.required {
        push(&mut bundles, parameter.name);
    }
    fields_describe(F, node, parameters, bundles.items, parameter.section, parameter.secret);
};

const field_describe := fn($role: Role, F: type, _: *mut Node, parameters: *mut Parameter[], parameter: Parameter)
requires role == .one_of
{
    unroll for variant in meta.variants(F) {
        let flag := meta.tag_find(variant, Flag).or(.{});
        let mut alternative := parameter_describe(flag, variant.name, meta.documentation(variant));
        alternative.section = name_pick(flag.section, parameter.section);
        alternative.secret = parameter.secret or meta.tag_find(variant, secret) is .some(_) or meta.holds_secret(
            variant.type,
        );
        alternative.bundles = parameter.bundles;
        alternative.alternative_of = parameter.name;
        alternative.alternative_required = parameter.required;
        push(parameters, alternative_describe(variant.type, alternative));
    }
};

const field_describe := fn($role: Role, F: type, node: *mut Node, _: *mut Parameter[], parameter: Parameter)
requires role == .command
{
    node.commands = commands_describe(F);
    node.command_required = parameter.required;
};

const alternative_describe := fn(F: type, parameter: Parameter) -> Parameter
requires F == void
{
    let mut alternative := parameter;
    alternative.kind = .boolean;
    return alternative;
};

const alternative_describe := fn(F: type, parameter: Parameter) -> Parameter
requires F != void
{
    let empty: ?F = .none;
    return shape_describe(&empty, parameter);
};

const shape_describe := fn(_: *?b8, parameter: Parameter) -> Parameter {
    let mut shaped := parameter;
    shaped.kind = .boolean;
    shaped.expected = "true|false";
    return shaped;
};

const shape_describe := fn(_: *?Slice(*$E), parameter: Parameter) -> Parameter {
    let element: ?E = .none;
    let mut shaped := shape_describe(&element, parameter);
    shaped.kind = .value;
    shaped.repeated = true;
    return shaped;
};

const shape_describe := fn(_: *?$E[$count], parameter: Parameter) -> Parameter
requires count > 0
{
    let element: ?E = .none;
    let mut shaped := shape_describe(&element, parameter);
    shaped.kind = .value;
    shaped.count = count;
    return shaped;
};

const shape_describe := fn(_: *?$F, parameter: Parameter) -> Parameter
requires meta.kind(F) is .enum
{
    let mut shaped := parameter;
    shaped.choices = choices_describe(F);
    let mut names := text.Buffer.create(meta.arena());
    for (index, choice) in shaped.choices |> iter.enumerate() {
        append(&mut names, if index > 0 { "|" } else { "" });
        append(&mut names, choice.name);
    }
    shaped.expected = name_pick(parameter.expected, names.view());
    return shaped;
};

const shape_describe := fn(_: *?$F, parameter: Parameter) -> Parameter
requires is_plain(F)
{
    let mut shaped := parameter;
    shaped.expected = name_pick(parameter.expected, meta.type_info(F).name);
    if parameter.hint is .automatic {
        shaped.hint = if F == String { .files } else { .nothing };
    }
    return shaped;
};

/// Whether a value of `F` is one word its own `parse` reads.
const is_plain := fn(F: type) -> b8 {
    return F != b8 and meta.generic(F) != Slice and not (meta.kind(F) is .enum) and not (meta.kind(F) is .array);
};

const choices_describe := fn(E: type) -> Slice(*Choice) {
    let mut choices := list.DynamicArray(Choice).create(meta.arena());
    for value in meta.values(E) {
        let name := kept(enum_name(*value).copy(meta.arena()));
        push(&mut choices, .{ name, documentation = meta.documentation(*value) });
    }
    return choices.items;
};

/// The debug form of an enum value is `.name`, whatever its type attaches.
const enum_name := fn(value: $E) -> String {
    return f"{value:?}"[1..];
};

const default_describe := fn(value: *?$F) -> String {
    return switch *value {
        case .some(inner): { default_describe(&inner) };
        case .none: { "" };
    };
};

const default_describe := fn(value: *$F) -> String
requires meta.kind(F) is .enum
{
    return kept(enum_name(*value).copy(meta.arena()));
};

const default_describe := fn(value: *$F) -> String
requires meta.generic(F) != Option and not (meta.kind(F) is .enum)
{
    let written := f"{*value:?}";
    let is_long := meta.generic(F) == Slice or meta.kind(F) is .union or written.count > 40;
    return if is_long { "" } else { kept(written.copy(meta.arena())) };
};

// What fails the build. The errors stand at the fields, so a check over the calls reports them and not `parse`.

@check
const names_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let mut types := list.DynamicArray(type).create(meta.arena());
    for call in checked.calls(parse) {
        push(&mut types, call.type);
    }
    for call in checked.calls(parse_from) {
        push(&mut types, meta.argument_types(call.type)[0]);
    }
    for (index, T) in types.items |> iter.enumerate() {
        if types.items[0 .. index] |> iter.any(fn(other) other == T) {
            continue;
        }
        let mut names := list.DynamicArray(String).create(meta.arena());
        push(&mut names, HELP.name);
        push(&mut names, COMPLETIONS.name);
        let program_tag := meta.tag_find(*T, Program).or(.{});
        if program_tag.version.count > 0 {
            push(&mut names, VERSION.name);
        }
        if program_tag.name.count > 0 and not is_name(program_tag.name) {
            report(&mut found, meta.type_span(*T), f"`{program_tag.name}` is no name for a program");
        }
        type_check(*T, .{ names = names.items }, &mut found);
    }
    return found.items;
};

/// The names and variables taken above a command, which its own may not repeat, since every flag stands below it too.
const Taken := struct {
    names: Slice(*String) = .{};
    variables: Slice(*String) = .{};
};

const type_check := fn(T: type, above: Taken, found: *mut meta.Diagnostic[])
limit depth 64
{
    if meta.kind(T) is .union {
        commands_check(T, above, found);
        return;
    }
    if T == void or T == Slice(*String) {
        return;
    }
    let mut names := copied(above.names, meta.arena());
    let mut variables := copied(above.variables, meta.arena());
    let mut commands: ?type = .none;
    let mut has_positional := false;
    let mut remaining: ?String = .none;
    let mut pending := list.DynamicArray(type).create(meta.arena());
    push(&mut pending, T);
    let mut index: u64 = 0;
    while index < pending.items.count limit none {
        if not convert.has_parts(pending.items[index]) {
            let message := "a command line is read into a struct that is not `@opaque` and has a `b8` for every `b1`";
            report(found, meta.type_span(pending.items[index]), message);
        }
        for field in meta.fields(pending.items[index]) {
            let inner := inner_type(field.type);
            if is_flattened(field, inner) {
                push(&mut pending, inner);
                continue;
            }
            if meta.tag_find(field, OneOf) is .some(_) {
                union_check(inner, field.span, found);
                for variant in meta.variants(inner) {
                    let tag_span := meta.tag_span(variant, Flag).or(variant.span);
                    let flag := meta.tag_find(variant, Flag).or(.{});
                    flag_check(flag, variant.name, variant.span, tag_span, &mut names, &mut variables, found);
                    delimiter_check(flag, variant.type, tag_span, found);
                }
                continue;
            }
            if meta.kind(inner) is .union {
                if commands is .some(_) {
                    report(found, field.span, "a command has one union of subcommands");
                }
                commands = .some(inner);
                continue;
            }
            let flag := meta.tag_find(field, Flag).or(.{});
            let tag_span := meta.tag_span(field, Flag).or(field.span);
            flag_check(flag, field.name, field.span, tag_span, &mut names, &mut variables, found);
            delimiter_check(flag, inner, tag_span, found);
            if meta.tag_find(field, Positional) is .some(_) {
                if let .some(name) := remaining {
                    report(found, field.span, f"`{name}` already takes every word left");
                }
                has_positional = true;
                if meta.generic(inner) == Slice {
                    remaining = .some(field.name);
                }
            }
        }
        index += 1;
    }
    if let .some(inner) := commands {
        if has_positional {
            report(found, meta.type_span(T), "a word is either a positional or a subcommand, never both");
        }
        commands_check(inner, .{ names = names.items, variables = variables.items }, found);
    }
};

const commands_check := fn(U: type, above: Taken, found: *mut meta.Diagnostic[])
limit depth 64
{
    union_check(U, meta.type_span(U), found);
    let mut names := list.DynamicArray(String).create(meta.arena());
    for variant in meta.variants(U) {
        let tag := meta.tag_find(variant, Command).or(.{});
        name_take(name_pick(tag.name, variant.name), variant.span, &mut names, found);
        for alias in tag.aliases {
            name_take(*alias, meta.tag_span(variant, Command).or(variant.span), &mut names, found);
        }
        type_check(variant.type, above, found);
    }
};

/// Refuses a union that could trap on what a line says, R-240: only a whole one can be asked its `requires`.
const union_check := fn(U: type, span: meta.Span, found: *mut meta.Diagnostic[]) {
    let refusal := convert.union_help(U);
    if refusal.count > 0 {
        report(found, span, refusal);
    }
};

const delimiter_check := fn(flag: Flag, F: type, tag_span: meta.Span, found: *mut meta.Diagnostic[]) {
    if flag.delimiter is .none {
        return;
    }
    if meta.generic(F) != Slice {
        report(found, tag_span, "a delimiter splits the elements of a slice");
    } else if meta.kind(meta.element_of(F)) is .array {
        report(found, tag_span, "a delimiter splits one word, and an element here takes several");
    }
};

const flag_check := fn(
    flag: Flag,
    declared: String,
    declared_span: meta.Span,
    tag_span: meta.Span,
    names: *mut String[],
    variables: *mut String[],
    found: *mut meta.Diagnostic[],
) {
    let name_span := if flag.name.count > 0 { tag_span } else { declared_span };
    if not is_flag_name(name_pick(flag.name, declared)) or not (flag.aliases
        |> iter.all(fn(alias) is_flag_name(*alias))) {
            report(found, tag_span, "a flag's name starts with a letter or `_`, since `-5` is a value");
        }
    name_take(name_pick(flag.name, declared), name_span, names, found);
    for alias in flag.aliases {
        name_take(*alias, tag_span, names, found);
    }
    if flag.environment.count > 0 {
        if contains(variables.items, flag.environment) {
            report(found, tag_span, f"two flags read `{flag.environment}`");
        }
        push(variables, flag.environment);
    }
};

const name_take := fn(name: String, span: meta.Span, names: *mut String[], found: *mut meta.Diagnostic[]) {
    if not is_name(name) {
        report(
            found,
            span,
            f"`{name}` is no name for a command line: letters, digits, `_`, `-` and `.`, no sign first",
        );
    }
    if contains(names.items, name) {
        report(found, span, f"`{name}` is already a name on this command line");
    }
    push(names, name);
};

/// Names stand in completion scripts, help and messages, so none holds what a shell reads as more than a word, a space,
/// a quote or `$(`.
const is_name := fn(name: String) -> b8 {
    let is_plain_word := name.bytes()
        |> iter.all(
            fn(byte) switch *byte {
                case 'a' ..= 'z', 'A' ..= 'Z', '0' ..= '9', '_', '-', '.': { true };
                case _: { false };
            },
        );
    return is_plain_word and name.count > 0 and not text.starts_with(name, "-");
};

const report := fn(found: *mut meta.Diagnostic[], span: meta.Span, message: String) {
    push(found, meta.Diagnostic.error(span, message));
};

// Reading a line: first the words into assignments, over the description alone, then each field from its assignments.

/// The command a line has reached.
const Line := struct {
    program: String;
    /// The program and the commands named so far, `git remote add`.
    path: String;
    /// The root and each command chosen below it.
    nodes: (*Node)[] = .{};
    /// The argument that chose each command below the root.
    chosen: u64[] = .{};
    /// Whether a `Form` is read, which has none of the parser's own flags and no environment.
    is_form: b8 = false;
};

/// One use of one parameter, its words not yet read as the parameter's type.
const Assignment := struct {
    parameter: *Parameter;
    words: Slice(*String);
    /// The index of the argument that holds the first word, `.none` for one from the environment.
    argument: ?u64;
    /// Whether `+name` gave it, so that the argument is the flag itself.
    plus: b8 = false;
    /// Whether `-/` comments it out.
    ignored: b8 = false;
    /// The next use of the same parameter.
    next: ?u64 = .none;
};

/// The uses of one parameter, as indices of `Reading.assignments`, each linked to the next.
const Given := struct {
    parameter: *Parameter;
    first: u64;
    last: u64;
    /// The last one that `-/` does not comment out.
    active: ?u64 = .none;
};

const Reading := struct {
    line: Line;
    words: Slice(*String);
    assignments: Assignment[] = .{};
    /// One entry for each parameter used, so that reading a field costs its own uses and not the whole line's.
    given: Given[] = .{};
    /// The entry of the last use, which is the next one's as well where a slice takes a long line.
    recent: u64 = 0;
    /// For each word, whether it belongs to a `#secret` value.
    secrets: Slice(*mut b8);
    /// The word that chose the external command, and the words after it.
    external: Slice(*String) = .{};
    /// The values of the line's `Diagnostics` field, if it has one.
    diagnostics: ?Diagnostics = .none;
};

const reading_make := fn(line: Line, words: Slice(*String)) -> Reading {
    return .{ line, words, secrets = kept(context.allocator.push_slice(b8, words.count)) };
};

const line_start := fn(root: *Node) -> Line {
    let program := name_pick(root.program.name, program_name(context.environment.program));
    let mut line: Line = .{ program, path = program };
    push(&mut line.nodes, root);
    return line;
};

const Line.node := fn(line: *Line) -> *Node {
    return line.nodes.items[line.nodes.items.count - 1];
};

const Word := union {
    plain;
    plus: String;
    flag: struct {
        name: String;
        ignored: b8;
    };
};

const word_read := fn(word: String) -> Word {
    if let .some(name) := text.strip_prefix(word, "-/") {
        return .flag(.{ name, ignored = true });
    }
    if let .some(name) := text.strip_prefix(word, "-") and is_flag_name(name) {
        return .flag(.{ name, ignored = false });
    }
    if let .some(name) := text.strip_prefix(word, "+") and is_flag_name(name) {
        return .plus(name);
    }
    return .plain;
};

/// A second `-` counts, so `--count` is a misspelt flag and never a value.
const is_flag_name := fn(name: String) -> b8 {
    if name.count == 0 {
        return false;
    }
    return switch name.bytes()[0] {
        case 'a' ..= 'z', 'A' ..= 'Z', '_', '-', 0x80 ..= 0xFF: { true };
        case _: { false };
    };
};

const line_read := fn(reading: *mut Reading) -> Result(void, union { usage: Usage; }) {
    line_scan(reading)!;
    environment_read(reading);
    return line_check(reading);
};

const line_scan := fn(reading: *mut Reading) -> Result(void, union { usage: Usage; }) {
    let words := reading.words;
    let mut position: u64 = 0;
    let mut index: u64 = 0;
    let mut flags_ended := false;
    while index < words.count limit none {
        let at := index;
        let word: String = *words[at];
        index += 1;
        if word == "--" and not flags_ended {
            flags_ended = true;
            continue;
        }
        switch if flags_ended { .plain } else { word_read(word) } {
            case .plain: {
                let node := reading.line.node();
                if flags_ended and let .some(parameter) := trailing_find(node) {
                    index = positional_take(reading, parameter, at)!;
                    continue;
                }
                if node.commands.count > 0 {
                    let command := command_find(reading, at)!;
                    push(&mut reading.line.nodes, command);
                    push(&mut reading.line.chosen, at);
                    reading.line.path = long_kept(f"{reading.line.path} {command.name}");
                    position = 0;
                    if command.external {
                        reading.external = words[at..];
                        break;
                    }
                    continue;
                }
                let .some(parameter) := positional_at(node, position) else {
                    let told := argument_told(reading, at);
                    let message := f"{reading.line.path} takes no argument `{told}`";
                    return .error(.usage(usage_make(reading, .unknown, told, .some(at), message, .none)));
                };
                if parameter.place == .verbatim {
                    let mut rest := at;
                    while rest < words.count limit none {
                        rest = positional_take(reading, parameter, rest)!;
                    }
                    break;
                }
                index = positional_take(reading, parameter, at)!;
                if not parameter.repeated {
                    position += 1;
                }
            };
            case .plus(name): {
                let parameter := flag_find(reading, at, name)!;
                let implied: ?String = if parameter.kind == .boolean { .some("true") } else { parameter.plus };
                if parameter.kind == .counter {
                    use_push(reading, .{ parameter, words = .{}, argument = .some(at), plus = true });
                } else if let .some(value) := implied {
                    use_push(reading, .{ parameter, words = one_word(value), argument = .some(at), plus = true });
                } else {
                    return .error(.usage(value_missing(reading, parameter, at)));
                }
            };
            case .flag(flag): {
                let parameter := flag_find(reading, at, flag.name)!;
                if parameter.kind == .bare {
                    if not flag.ignored {
                        bare_print(&reading.line, parameter, flag.name);
                    }
                    continue;
                }
                let end := index + parameter.count;
                if end > words.count {
                    return .error(.usage(value_missing(reading, parameter, at)));
                }
                let taken := words[index .. end];
                if parameter.kind == .boolean and *taken[0] != "true" and *taken[0] != "false" {
                    return .error(.usage(value_missing(reading, parameter, at)));
                }
                let use: Assignment = .{ parameter, words = taken, argument = .some(index), ignored = flag.ignored };
                index = end;
                if parameter.name == COMPLETIONS.name and not reading.line.is_form {
                    let shell := use_read(Shell, reading, &use)!;
                    if not flag.ignored {
                        io.print(completions_text(&reading.line, shell));
                        process.exit(0);
                    }
                    continue;
                }
                use_push(reading, use);
            };
        }
    }
};

/// Takes the words of one value from `at` on, those after the first whatever they start with, as a flag does,
/// and returns where the line goes on.
const positional_take := fn(
    reading: *mut Reading,
    parameter: *Parameter,
    at: u64,
) -> Result(u64, union { usage: Usage; }) {
    let end := at + parameter.count;
    if end > reading.words.count {
        // Part of a secret is as secret, and the error points at it.
        secrets_mark(reading, parameter, at, reading.words.count);
        return .error(.usage(value_missing(reading, parameter, at)));
    }
    use_push(reading, .{ parameter, words = reading.words[at .. end], argument = .some(at) });
    return .value(end);
};

const secrets_mark := fn(reading: *mut Reading, parameter: *Parameter, start: u64, end: u64) {
    if parameter.secret {
        for index in start .. end {
            reading.secrets[index] = true;
        }
    }
};

const bare_print := fn(line: *Line, parameter: *Parameter, written: String) -> noreturn {
    if parameter.name == VERSION.name {
        io.println(f"{line.program} {line.nodes.items[0].program.version}");
    } else {
        let length: HelpLength = if written == HELP.name { .full } else { .short };
        io.print(help_text(line, length, terminal.color(.output)));
    }
    process.exit(0);
};

/// Keeps one use, or one for each part its delimiter splits the word into.
const use_push := fn(reading: *mut Reading, use: Assignment) {
    // `+name` gives no word of the line, and what the environment gives has no place on it.
    if not use.plus and let .some(first) := use.argument {
        secrets_mark(reading, use.parameter, first, first + use.words.count);
    }
    let .some(delimiter) := use.parameter.delimiter else {
        use_keep(reading, use);
        return;
    };
    for part in text.split(*use.words[0], delimiter) {
        let mut piece := use;
        piece.words = one_word(part);
        use_keep(reading, piece);
    }
};

const use_keep := fn(reading: *mut Reading, use: Assignment) {
    let index := reading.assignments.items.count;
    push(&mut reading.assignments, use);

    let place := given_place(reading, use.parameter.name);
    reading.recent = place;
    if place == reading.given.items.count {
        push(&mut reading.given, .{ parameter = use.parameter, first = index, last = index });
    } else {
        reading.assignments[reading.given[place].last].next = .some(index);
    }
    reading.given[place].last = index;
    if not use.ignored {
        reading.given[place].active = .some(index);
    }
};

/// The entry of the parameter called `name`, the count of them where it was not used. No two parameters a line can
/// reach share a name.
const given_place := fn(reading: *Reading, name: String) -> u64 {
    let used := reading.given.items;
    if reading.recent < used.count and used[reading.recent].parameter.name == name {
        return reading.recent;
    }
    for place in 0 .. used.count {
        if used[place].parameter.name == name {
            return place;
        }
    }
    return used.count;
};

/// The walk over the uses of one parameter, in the order of the line.
const Uses := struct {
    reading: *Reading;
    at: ?u64;
};

const uses_of := fn(reading: *Reading, name: String) -> Uses {
    let place := given_place(reading, name);
    let is_used := place < reading.given.items.count;
    return .{ reading, at = if is_used { .some(reading.given[place].first) } else { .none } };
};

const Uses.Item := *Assignment;

const Uses.walk := fn(uses: Uses) -> Uses {
    return uses;
};

const Uses.next := fn(uses: *mut Uses) -> ?*Assignment {
    let use := &uses.reading.assignments[uses.at?];
    uses.at = use.next;
    return .some(use);
};

/// Takes from the environment what the line leaves out. An alternative on the line silences the variables of the rest.
const environment_read := fn(reading: *mut Reading) {
    for node in reading.line.nodes.items {
        for parameter in node.parameters {
            let is_settled := reading.given.items
                |> iter.any(fn(used) is_on_line(reading, used) and is_same_choice(used.parameter, parameter));
            if parameter.environment.count == 0 or is_settled {
                continue;
            }
            if let .some(value) := environment_value(parameter.environment) {
                let words := if parameter.count == 1 {
                    one_word(value)
                } else {
                    kept(text.fields(value) |> iter.collect(context.allocator))
                };
                use_push(reading, .{ parameter, words, argument = .none });
            }
        }
    }
};

const is_on_line := fn(reading: *Reading, used: *Given) -> b8 {
    return switch used.active {
        case .some(index): { reading.assignments[index].argument is .some(_) };
        case .none: { false };
    };
};

const environment_value := fn(wanted: String) -> ?String {
    return environment.variable_find(context.environment.variables, wanted);
};

const is_same_choice := fn(left: *Parameter, right: *Parameter) -> b8 {
    let is_alternative := right.alternative_of.count > 0 and left.alternative_of == right.alternative_of;
    return left.name == right.name or is_alternative;
};

/// Reports what is missing and what excludes what.
const line_check := fn(reading: *Reading) -> Result(void, union { usage: Usage; }) {
    let path := reading.line.path;
    for node in reading.line.nodes.items {
        for parameter in node.parameters {
            if parameter.alternative_of.count > 0 {
                alternatives_check(reading, node, parameter)!;
            } else if parameter.required and is_wanted(reading, node, parameter) and not is_given(reading, parameter) {
                let message := f"{path} needs `{parameter_text(parameter)}`";
                let label := parameter_label(parameter);
                return .error(.usage(usage_make(reading, .missing, label, .none, message, .none)));
            }
        }
    }
    if reading.line.node().command_required {
        let message := long_kept(f"{path} needs a command\n\n{help_text(&reading.line, .short, false)}");
        return .error(.usage(.{ kind = .missing, flag = "", argument = .none, message }));
    }
};

const is_given := fn(reading: *Reading, parameter: *Parameter) -> b8 {
    return use_last(reading, parameter.name) is .some(_);
};

const use_last := fn(reading: *Reading, name: String) -> ?*Assignment {
    let place := given_place(reading, name);
    if place == reading.given.items.count {
        return .none;
    }
    return .some(&reading.assignments[reading.given[place].active?]);
};

/// Whether what the parameter belongs to is there: always, or once a flag of its innermost optional struct is given.
const is_wanted := fn(reading: *Reading, node: *Node, parameter: *Parameter) -> b8 {
    let count := parameter.bundles.count;
    return count == 0 or is_bundle_given(reading, node, *parameter.bundles[count - 1]);
};

const is_bundle_given := fn(reading: *Reading, node: *Node, bundle: String) -> b8 {
    return node.parameters |> iter.any(fn(member) contains(member.bundles, bundle) and is_given(reading, member));
};

/// Checks the alternatives of one union, at the first of them.
const alternatives_check := fn(
    reading: *Reading,
    node: *Node,
    first: *Parameter,
) -> Result(void, union { usage: Usage; }) {
    let mut members: String[] = .{};
    let mut used: ?*Parameter = .none;
    for member in node.parameters {
        if member.alternative_of != first.alternative_of {
            continue;
        }
        if members.items.count == 0 and member.name != first.name {
            return;
        }
        push(&mut members, f"`{parameter_text(member)}`");
        let .some(use) := use_last(reading, member.name) else {
            continue;
        };
        if let .some(other) := used {
            let message := f"`-{other.name}` and `-{member.name}` exclude each other";
            return .error(.usage(usage_make(reading, .conflict, f"-{member.name}", use.argument, message, .none)));
        }
        used = .some(member);
    }
    if used is .none and first.alternative_required and is_wanted(reading, node, first) {
        let choices := joined(members.items, ", ");
        let message := f"{reading.line.path} needs one of {choices}";
        return .error(.usage(usage_make(reading, .missing, first.alternative_of, .none, message, .none)));
    }
};

const command_find := fn(reading: *Reading, at: u64) -> Result(*Node, union { usage: Usage; }) {
    let word: String = *reading.words[at];
    let mut names: String[] = .{};
    let mut external: ?*Node = .none;
    for command in reading.line.node().commands {
        if command.external {
            external = .some(command);
            continue;
        }
        if command.name == word or contains(command.aliases, word) {
            return .value(command);
        }
        if not command.hidden {
            push(&mut names, command.name);
        }
    }
    if let .some(command) := external {
        return .value(command);
    }
    let told := argument_told(reading, at);
    let message := f"{reading.line.path} has no command `{told}`";
    return .error(.usage(usage_make(reading, .unknown, told, .some(at), message, closest(word, names.items))));
};

const positional_at := fn(node: *Node, position: u64) -> ?*Parameter {
    return node.parameters
        |> iter.filter(fn(parameter) parameter.place == .positional or parameter.place == .verbatim)
        |> iter.skip(position)
        |> iter.first();
};

const trailing_find := fn(node: *Node) -> ?*Parameter {
    return node.parameters |> iter.find(fn(parameter) parameter.place == .trailing);
};

/// A flag of the command the line has reached, else of a command above it, else the parser's own.
const flag_find := fn(reading: *Reading, at: u64, name: String) -> Result(*Parameter, union { usage: Usage; }) {
    if let .some(parameter) := flag_named(&reading.line, name) {
        return .value(parameter);
    }
    let mut names: String[] = .{};
    for flag in flags_reached(&reading.line) {
        let parameter: *Parameter = *flag;
        if not parameter.hidden {
            push(&mut names, parameter.name);
        }
    }
    // `--count` and `-count=3` are other programs' spellings, so the suggestion looks past them.
    let mut bare := name;
    while text.starts_with(bare, "-") limit none {
        bare = bare[1..];
    }
    if let .some((before, _)) := text.cut(bare, '=') {
        bare = before;
    }
    let suggestion: ?String = switch closest(bare, names.items) {
        case .some(found): { .some(f"-{found}") };
        case .none: { .none };
    };
    let told := argument_told(reading, at);
    let message := f"{reading.line.path} has no flag `{told}`";
    return .error(.usage(usage_make(reading, .unknown, told, .some(at), message, suggestion)));
};

/// Without a list of the flags, since a line may hold thousands.
const flag_named := fn(line: *Line, name: String) -> ?*Parameter {
    for node in line.nodes.items |> iter.reverse() {
        for parameter in node.parameters {
            if parameter.place == .flag and is_named(parameter, name) {
                return .some(parameter);
            }
        }
    }
    if line.is_form {
        return .none;
    }
    if is_named(&HELP, name) {
        return .some(&HELP);
    }
    if is_named(&VERSION, name) and line.nodes.items[0].program.version.count > 0 {
        return .some(&VERSION);
    }
    return if is_named(&COMPLETIONS, name) { .some(&COMPLETIONS) } else { .none };
};

const is_named := fn(parameter: *Parameter, name: String) -> b8 {
    return parameter.name == name or contains(parameter.aliases, name);
};

const flags_reached := fn(line: *Line) -> Slice(**Parameter) {
    let mut flags: (*Parameter)[] = .{};
    for node in line.nodes.items |> iter.reverse() {
        for parameter in node.parameters {
            if parameter.place == .flag {
                push(&mut flags, parameter);
            }
        }
    }
    if line.is_form {
        return flags.items;
    }
    push(&mut flags, &HELP);
    if line.nodes.items[0].program.version.count > 0 {
        push(&mut flags, &VERSION);
    }
    push(&mut flags, &COMPLETIONS);
    return flags.items;
};

// From assignments to values. `name` is the field's name on the line, and `depth` counts the commands above the struct.

const payload_read := fn(T: type, reading: *mut Reading, depth: u64) -> Result(T, union { usage: Usage; })
requires T: Structure and T != Slice(*String)
{
    // No `T` stands before every field is read, since one that breaks its `requires` would trap.
    const PARTS := convert.Parts(T);
    let mut parts := meta.unwritten(PARTS);
    let mut written: Value[] = .{};
    unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
        const PART := meta.fields(PARTS)[index];
        const INNER := inner_type(field.type);
        const ROLE := field_role(field, INNER);
        let name := name_pick(meta.tag_find(field, Flag).or(.{}).name, field.name);
        let is_optional := meta.generic(field.type) == Option or meta.field_default(field) is .some(_);
        let mut found: ?INNER = .none;
        field_read(ROLE, &mut found, reading, depth, name, is_optional)!;
        if not reading.line.is_form {
            push(&mut written, value_describe(reading, depth, name, ROLE));
        }
        if let .some(value) := found {
            meta.field_set(&mut parts, PART, value);
        } else {
            if let .some(value) := meta.field_default(field) {
                meta.field_set(&mut parts, PART, value);
            } else {
                meta.field_set(&mut parts, PART, absent_value(field.type));
            }
        }
    }
    let .some(options) := convert.checked(T, parts) else {
        return .error(.usage(clause_broken(T, reading, &parts)));
    };
    if not reading.line.is_form {
        record_keep(.{ type_name = meta.type_info(T).name, values = written.items, reading });
    }
    if T == Diagnostics {
        reading.diagnostics = .some(options);
    }
    return .value(options);
};

/// The usage error of a struct whose fields each read and together break its `requires`. It names the entry as the
/// source writes it, and so no value, which may be a secret.
const clause_broken := fn(T: type, reading: *Reading, parts: *convert.Parts(T)) -> Usage {
    let path := reading.line.path;
    let message := switch convert.broken(T, parts) {
        case .some(entry): {
            let rule := meta.source(entry);
            f"{path} needs `{rule}`"
        };
        case .none: { f"{path} does not take these values together" };
    };
    return usage_make(reading, .invalid, "", .none, message, .none);
};

const payload_read := fn(T: type, reading: *mut Reading, depth: u64) -> Result(T, union { usage: Usage; })
requires meta.kind(T) is .union
{
    let command: *Node = *reading.line.nodes.items[depth + 1];
    unroll for variant in meta.variants(T) {
        if name_pick(meta.tag_find(variant, Command).or(.{}).name, variant.name) == command.name {
            return .value(meta.variant_make(T, variant, payload_read(variant.type, reading, depth + 1)!));
        }
    }
    unreachable(f"no variant is named {command.name}");
};

const payload_read := fn(T: type, _: *mut Reading, _: u64) -> Result(T, union { usage: Usage; })
requires T == void
{};

const payload_read := fn(T: type, reading: *mut Reading, _: u64) -> Result(T, union { usage: Usage; })
requires T == Slice(*String)
{
    return .value(reading.external);
};

/// The value of a field the line leaves out and no default fills: `.none`, since a required one was reported before.
const absent_value := fn(F: type) -> F
requires meta.generic(F) == Option
{
    return .none;
};

const absent_value := fn(F: type) -> F
requires meta.generic(F) != Option
{
    unreachable("a required field was not reported missing");
};

/// The earliest use a cursor stands at, whose cursor moves on.
const use_earliest := fn(reading: *Reading, cursors: *mut u64[]) -> ?*Assignment {
    let mut earliest := u64.maximum;
    let mut place: u64 = 0;
    for index in 0 .. cursors.items.count {
        if cursors[index] < earliest {
            earliest = cursors[index];
            place = index;
        }
    }
    if earliest == u64.maximum {
        return .none;
    }
    let use := &reading.assignments[earliest];
    cursors[place] = use.next.or(u64.maximum);
    return .some(use);
};

const value_describe := fn(reading: *Reading, depth: u64, name: String, role: Role) -> Value {
    if role == .command {
        let is_chosen := reading.line.chosen.items.count > depth;
        return .{
            flag = name,
            written = if is_chosen { reading.line.nodes.items[depth + 1].name } else { "" },
            source = if is_chosen { .line(reading.line.chosen.items[depth]) } else { .default },
        };
    }

    let mut value: Value = .{ flag = f"-{name}", written = "", source = .default };
    for parameter in reading.line.nodes.items[depth].parameters {
        if role != .flatten and parameter.name == name {
            value.flag = parameter_label(parameter);
            let is_hidden := parameter.secret and parameter.default_text.count > 0;
            value.written = if is_hidden { REDACTED } else { parameter.default_text };
        }
    }
    // The next use of each parameter that is part of the field, so that their words come out in the line's order.
    let mut cursors: u64[] = .{};
    for used in reading.given.items {
        let is_part := switch role {
            case .flatten: { contains(used.parameter.bundles, name) };
            case .one_of: { used.parameter.alternative_of == name };
            case _: { used.parameter.name == name };
        };
        if is_part {
            push(&mut cursors, used.first);
        }
    }
    let mut words: String[] = .{};
    loop limit none {
        let .some(use) := use_earliest(reading, &mut cursors) else {
            break;
        };
        if use.ignored {
            continue;
        }
        let parameter := use.parameter;
        if role != .value {
            push(&mut words, parameter_label(parameter));
        }
        for word in use.words {
            push(&mut words, if parameter.secret { REDACTED } else { word_shown(*word) });
        }
        value.source = switch use.argument {
            case .some(argument): { .line(argument) };
            case .none: { .environment(parameter.environment) };
        };
    }
    if words.items.count > 0 {
        value.written = joined(words.items, " ");
    }
    value.flag = long_kept(value.flag);
    value.written = long_kept(value.written);
    return value;
};

/// A repeated flag that is no slice keeps its last value. An ignored one is read all the same.
const field_read := fn(
    $role: Role,
    found: *mut ?$F,
    reading: *mut Reading,
    _: u64,
    name: String,
    _: b8,
) -> Result(void, union { usage: Usage; })
requires role == .value and meta.generic(F) != Slice
{
    for use in uses_of(reading, name) {
        let value := use_read(F, reading, use)!;
        if not use.ignored {
            *found = .some(value);
        }
    }
};

const field_read := fn(
    $role: Role,
    found: *mut ?Slice(*$E),
    reading: *mut Reading,
    _: u64,
    name: String,
    _: b8,
) -> Result(void, union { usage: Usage; })
requires role == .value
{
    let mut elements: E[] = .{};
    for use in uses_of(reading, name) {
        let value := use_read(E, reading, use)!;
        if not use.ignored {
            push(&mut elements, value);
        }
    }
    if elements.items.count > 0 {
        *found = .some(elements.items);
    }
};

/// `-name 3` sets the count and `+name` adds one to it.
const field_read := fn(
    $role: Role,
    found: *mut ?$F,
    reading: *mut Reading,
    _: u64,
    name: String,
    _: b8,
) -> Result(void, union { usage: Usage; })
requires role == .counter
{
    for use in uses_of(reading, name) {
        if use.plus {
            let .value(more) := math.add_checked(found.or(0), 1) else {
                return .error(.usage(value_wrong(reading, use, "one more", "")));
            };
            *found = .some(more);
        } else {
            let value := use_read(F, reading, use)!;
            if not use.ignored {
                *found = .some(value);
            }
        }
    }
};

const field_read := fn(
    $role: Role,
    found: *mut ?$F,
    reading: *mut Reading,
    depth: u64,
    name: String,
    is_optional: b8,
) -> Result(void, union { usage: Usage; })
requires role == .flatten
{
    // `Diagnostics` is read on every line, since a run without a seed draws one.
    if F == Diagnostics or not is_optional or is_bundle_given(reading, *reading.line.nodes.items[depth], name) {
        *found = .some(payload_read(F, reading, depth)!);
    }
};

const field_read := fn(
    $role: Role,
    found: *mut ?$F,
    reading: *mut Reading,
    _: u64,
    _: String,
    _: b8,
) -> Result(void, union { usage: Usage; })
requires role == .one_of
{
    unroll for variant in meta.variants(F) {
        let name := name_pick(meta.tag_find(variant, Flag).or(.{}).name, variant.name);
        for use in uses_of(reading, name) {
            let value := alternative_read(variant.type, reading, use)!;
            if not use.ignored {
                *found = .some(meta.variant_make(F, variant, value));
            }
        }
    }
};

const field_read := fn(
    $role: Role,
    found: *mut ?$F,
    reading: *mut Reading,
    depth: u64,
    _: String,
    _: b8,
) -> Result(void, union { usage: Usage; })
requires role == .command
{
    if reading.line.nodes.items.count > depth + 1 {
        *found = .some(payload_read(F, reading, depth)!);
    }
};

/// Only `+stdin` chooses an alternative without a payload. `-stdin false` would name one without choosing it.
const alternative_read := fn(F: type, reading: *Reading, use: *Assignment) -> Result(F, union { usage: Usage; })
requires F == void
{
    if not use_read(b8, reading, use)! {
        return .error(.usage(value_wrong(reading, use, "false", "")));
    }
};

const alternative_read := fn(F: type, reading: *Reading, use: *Assignment) -> Result(F, union { usage: Usage; })
requires F != void
{
    return use_read(F, reading, use);
};

/// One use of a parameter: one word, or as many as an array has elements.
const use_read := fn(F: type, reading: *Reading, use: *Assignment) -> Result(F, union { usage: Usage; }) {
    let mut found: ?F = .none;
    words_read(&mut found, reading, use)!;
    let .some(value) := found else {
        unreachable("a use was read without a value");
    };
    return .value(value);
};

const words_read := fn(
    found: *mut ?$E[$count],
    reading: *Reading,
    use: *Assignment,
) -> Result(void, union { usage: Usage; }) {
    if use.words.count != count {
        return .error(.usage(value_wrong(reading, use, joined(use.words, " "), f", {count} words")));
    }
    let mut storage: meta.storage(E[count], 1);
    let elements := meta.storage_start(&mut storage);
    for index in 0 .. count {
        elements[index] = word_value(E, reading, use, *use.words[index])!;
    }
    *found = .some(*elements);
};

const words_read := fn(found: *mut ?$F, reading: *Reading, use: *Assignment) -> Result(void, union { usage: Usage; })
requires not (meta.kind(F) is .array)
{
    *found = .some(word_value(F, reading, use, *use.words[0])!);
};

const word_value := fn(F: type, _: *Reading, _: *Assignment, word: String) -> Result(F, union { usage: Usage; })
requires F == String
{
    return .value(word);
};

const word_value := fn(F: type, reading: *Reading, use: *Assignment, word: String) -> Result(F, union { usage: Usage; })
requires F == b8
{
    return switch word {
        case "true": { .value(true) };
        case "false": { .value(false) };
        case _: { .error(.usage(value_wrong(reading, use, word, ""))) };
    };
};

/// An enum value is its name alone, `release`, and otherwise what the enum's own `parse` reads.
const word_value := fn(F: type, reading: *Reading, use: *Assignment, word: String) -> Result(F, union { usage: Usage; })
requires meta.kind(F) is .enum
{
    const NAMES := choices_describe(F);
    let values := meta.values(F);
    for index in 0 .. NAMES.count {
        if NAMES[index].name == word {
            return .value(values[index]);
        }
    }
    let .value(value) := F.parse(word) else {
        return .error(.usage(value_wrong(reading, use, word, "")));
    };
    return .value(value);
};

const word_value := fn(F: type, reading: *Reading, use: *Assignment, word: String) -> Result(F, union { usage: Usage; })
requires F: Parseable and F != String and is_plain(F)
{
    return switch F.parse(word) {
        case .value(value): { .value(value) };
        case .error(reason): { .error(.usage(value_wrong(reading, use, word, f", {reason:?}"))) };
    };
};

// The line as text, for errors, the log and the crash report.

const command_line_make := fn(reading: *Reading) -> String {
    let mut parts: String[] = .{};
    for use in reading.assignments.items {
        if use.argument is .none {
            let value := if use.parameter.secret { REDACTED } else { word_shown(joined(use.words, " ")) };
            push(&mut parts, f"{use.parameter.environment}={value}");
        }
    }
    push(&mut parts, word_shown(context.environment.program));
    for index in 0 .. reading.words.count {
        push(&mut parts, argument_shown(reading, index));
    }
    return long_kept(joined(parts.items, " "));
};

const argument_shown := fn(reading: *Reading, index: u64) -> String {
    return if reading.secrets[index] { REDACTED } else { word_shown(*reading.words[index]) };
};

/// The argument an error is about. A flag's `=value` is left out, `-token=x` being no flag this parser knows but still
/// a token, and so is a plain word behind a secret, which is the rest of one that a space cut in two.
const argument_told := fn(reading: *Reading, index: u64) -> String {
    // A value first: one that starts with `-` reads as a flag.
    if reading.secrets[index] {
        return REDACTED;
    }
    let word: String = *reading.words[index];
    let is_plain_word := word_read(word) is .plain;
    if is_plain_word and index > 0 and reading.secrets[index - 1] {
        return REDACTED;
    }
    if not is_plain_word and let .some((name, _)) := text.cut(word, '=') {
        return f"{word_shown(name)}={REDACTED}";
    }
    return argument_shown(reading, index);
};

/// A word as a shell reads it back, in quotes only where it needs them. Control characters are escaped, so a word can
/// neither command the terminal it is shown on nor start a line of its own in a log.
const word_shown := fn(word: String) -> String {
    if has_control(word) {
        return quoted(word, .escaped);
    }
    let is_plain_word := word.count > 0
        and word.bytes()
        |> iter.all(
            fn(byte) switch *byte {
                case 'a' ..= 'z', 'A' ..= 'Z', '0' ..= '9', '_', '-', '+', '.', '/', ':', '=', ',', '@', '%': { true };
                case _: { false };
            },
        );
    return if is_plain_word { word } else { quoted(word, .shell) };
};

const has_control := fn(word: String) -> b8 {
    for character in word {
        if text.is_unprintable(character.value()) {
            return true;
        }
    }
    return false;
};

/// The line up to the argument at fault, which carets underline. What follows was not read yet, so it may hold a
/// secret and stays out.
const line_pointed := fn(reading: *Reading, at: u64) -> String {
    let mut shown: String[] = .{};
    push(&mut shown, reading.line.program);
    for index in 0 .. at {
        push(&mut shown, argument_shown(reading, index));
    }
    let before := joined(shown.items, " ");
    let fault := argument_told(reading, at);
    let more := if at + 1 < reading.words.count { " ..." } else { "" };
    let mut carets := text.Buffer.create(context.temporary);
    for _ in fault {
        append(&mut carets, "^");
    }
    let mut indent := text.Buffer.create(context.temporary);
    for _ in before {
        append(&mut indent, " ");
    }
    return f"  {before} {fault}{more}\n  {indent.view()} {carets.view()}\n";
};

// Usage errors.

const usage_make := fn(
    reading: *Reading,
    kind: UsageKind,
    flag: String,
    argument: ?u64,
    message: String,
    suggestion: ?String,
) -> Usage {
    let pointed := switch argument {
        case .some(at): { line_pointed(reading, at) };
        case .none: { "" };
    };
    let offered := switch suggestion {
        case .some(name): { f"closest: {name}\n" };
        case .none: { "" };
    };
    let whole := f"{message}\n{pointed}{offered}{usage_line(&reading.line)}";
    return .{ kind, flag = long_kept(flag), argument, message = long_kept(whole) };
};

const value_missing := fn(reading: *Reading, parameter: *Parameter, at: u64) -> Usage {
    let label := parameter_label(parameter);
    let message := if parameter.kind == .boolean {
        f"`{label}` needs `true` or `false`, write `+{parameter.name}` to set it"
    } else {
        let wanted := if parameter.count == 1 { "a value" } else { f"{parameter.count} words" };
        f"`{label}` needs {wanted}, write `{parameter_text(parameter)}`"
    };
    return usage_make(reading, .value, label, .some(at), message, .none);
};

const value_wrong := fn(reading: *Reading, use: *Assignment, word: String, reason: String) -> Usage {
    let parameter := use.parameter;
    let label := parameter_label(parameter);
    let origin := if use.argument is .none { f" from the environment variable {parameter.environment}" } else { "" };
    // The reason may quote the value, so a secret keeps both.
    let quoted_word := if has_control(word) { word_shown(word) } else { f"{word:?}" };
    let written := if parameter.secret { f"{REDACTED}{origin}" } else { f"{quoted_word}{origin}{reason}" };
    let message := f"`{label}` takes {parameter.expected}, not {written}";
    return usage_make(reading, .value, label, use.argument, message, .none);
};

/// The candidate the fewest edits away, the first of several, `.none` without any.
pub const closest := fn(word: String, candidates: Slice(*String)) -> ?String {
    let mut nearest: ?String = .none;
    let mut distance := u64.maximum;
    for candidate in candidates {
        let edits := edit_distance(word, *candidate);
        if edits < distance {
            nearest = .some(*candidate);
            distance = edits;
        }
    }
    return nearest;
};

/// Levenshtein's distance in bytes, over one row of its table, which the arena takes back.
const edit_distance := fn(left: String, right: String) -> u64 {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let row := kept(context.temporary.push_uninitialized(u64, right.count + 1));
    for (index, cell) in row |> iter.enumerate() {
        *cell = index;
    }
    for (above, left_byte) in left.bytes() |> iter.enumerate() {
        let mut diagonal := above;
        row[0] = above + 1;
        for (before, right_byte) in right.bytes() |> iter.enumerate() {
            let replaced := if *left_byte == *right_byte { diagonal } else { diagonal + 1 };
            diagonal = row[before + 1];
            row[before + 1] = math.min(replaced, math.min(row[before], diagonal) + 1);
        }
    }
    return row[right.count];
};

// Help.

const usage_line := fn(line: *Line) -> String {
    let node := line.node();
    let mut out := text.Buffer.create(context.temporary);
    append(&mut out, f"usage: {line.path}");
    let mut group := "";
    for parameter in node.parameters {
        if parameter.hidden {
            continue;
        }
        if parameter.alternative_of.count > 0 {
            if parameter.alternative_of != group {
                group = parameter.alternative_of;
                let mut members: String[] = .{};
                for member in node.parameters {
                    if member.alternative_of == group and not member.hidden {
                        push(&mut members, parameter_text(member));
                    }
                }
                let written := joined(members.items, "|");
                append(&mut out, if parameter.alternative_required { f" ({written})" } else { f" [{written}]" });
            }
            continue;
        }
        let separator := if parameter.place == .trailing { "-- " } else { "" };
        let written := f"{separator}{parameter_text(parameter)}";
        let is_needed := parameter.required and parameter.bundles.count == 0;
        append(&mut out, if is_needed { f" {written}" } else { f" [{written}]" });
        append(&mut out, if parameter.repeated { "..." } else { "" });
    }
    if node.commands.count > 0 {
        append(&mut out, if node.command_required { " <command>" } else { " [command]" });
    }
    append(&mut out, "\n");
    return out.view();
};

/// A parameter as a line writes it, `-count <u32>`, `+verbose`, `<path>`.
const parameter_text := fn(parameter: *Parameter) -> String {
    if parameter.place != .flag {
        let mut names: String[] = .{};
        for _ in 0 .. parameter.count {
            push(&mut names, f"<{parameter.name}>");
        }
        return joined(names.items, " ");
    }
    switch parameter.kind {
        case .bare: {
            return f"-{parameter.name}";
        };
        case .counter: {
            return f"+{parameter.name}";
        };
        case .boolean: {
            if parameter.required {
                return f"-{parameter.name} <true|false>";
            }
            return if parameter.default_text == "true" { f"-{parameter.name} false" } else { f"+{parameter.name}" };
        };
        case .value: {
            let mut out := text.Buffer.create(context.temporary);
            append(&mut out, f"-{parameter.name}");
            for _ in 0 .. parameter.count {
                append(&mut out, f" <{parameter.expected}>");
            }
            return out.view();
        };
    }
};

const parameter_label := fn(parameter: *Parameter) -> String {
    return if parameter.place == .flag { f"-{parameter.name}" } else { parameter.name };
};

const HelpLength := enum {
    /// The first paragraph of each `///` comment.
    short;
    /// All of each comment, an enum's values, and the text after the help.
    full;
};

const HelpRow := struct {
    section: String;
    name: String;
    documentation: String;
    choices: Slice(*Choice) = .{};
};

const Style := enum {
    heading;
    name;
    wrong;
};

const styled := fn(part: String, style: Style, color: b8) -> String {
    if not color {
        return part;
    }
    let code := switch style {
        case .heading: { "1;4" };
        case .name: { "1" };
        case .wrong: { "1;31" };
    };
    return f"\u{1b}[{code}m{part}\u{1b}[0m";
};

const help_text := fn(line: *Line, length: HelpLength, color: b8) -> String {
    let rows := help_rows(line, length);
    let width := rows |> iter.fold(0, fn(widest: u64, row: *HelpRow) math.max(widest, row.name.count));
    let node := line.node();
    let mut out := text.Buffer.create(context.temporary);
    append(&mut out, usage_line(line));
    if node.documentation.count > 0 {
        append(&mut out, f"\n{documentation_text(node.documentation, length)}\n");
    }
    for section in sections_find(rows) {
        let heading := styled(f"{*section}:", .heading, color);
        append(&mut out, f"\n{heading}\n");
        for row in rows |> iter.filter(fn(row) row.section == section) {
            // Padded before it is styled, since a style's bytes take no room on the screen.
            let padded := f"{row.name:<{width}}";
            let name := styled(padded, .name, color);
            append(&mut out, f"  {name}");
            let mut indent: u64 = 2;
            for documented in text.lines(row.documentation) {
                append(&mut out, f"{' ':<{indent}}{text.trim(documented)}\n");
                indent = width + 4;
            }
            if row.documentation.count == 0 {
                append(&mut out, "\n");
            }
            for choice in row.choices {
                let documented := documentation_text(choice.documentation, .short);
                append(&mut out, f"{' ':<{width + 6}}{choice.name}: {documented}\n");
            }
        }
    }
    let after := line.nodes.items[0].program.after_help;
    if length == .full and after.count > 0 and line.nodes.items.count == 1 {
        append(&mut out, f"\n{after}\n");
    }
    return out.view();
};

const documentation_text := fn(documentation: String, length: HelpLength) -> String {
    let whole := text.trim(documentation);
    if length == .short and let .some((first, _)) := text.cut(whole, "\n\n") {
        return first;
    }
    return whole;
};

const help_rows := fn(line: *Line, length: HelpLength) -> Slice(*HelpRow) {
    let mut rows: HelpRow[] = .{};
    let node := line.node();
    for command in node.commands {
        if not command.hidden and not command.external {
            let name := joined(names_all("", command.name, command.aliases), ", ");
            let documentation := documentation_text(command.documentation, .short);
            push(&mut rows, .{ section = name_pick(command.section, "commands"), name, documentation });
        }
    }
    for parameter in node.parameters {
        if parameter.place != .flag and not parameter.hidden {
            push(&mut rows, parameter_row(line, parameter, "arguments", length));
        }
    }
    for flag in flags_reached(line) {
        let parameter: *Parameter = *flag;
        if not parameter.hidden {
            let is_above := line.nodes.items[0 .. line.nodes.items.count - 1]
                |> iter.any(fn(above) above.parameters |> iter.any(fn(held) held.name == parameter.name));
            push(&mut rows, parameter_row(line, parameter, if is_above { "shared flags" } else { "flags" }, length));
        }
    }
    return rows.items;
};

const parameter_row := fn(line: *Line, parameter: *Parameter, section: String, length: HelpLength) -> HelpRow {
    let mut documentation := text.Buffer.create(context.temporary);
    append(&mut documentation, documentation_text(parameter.documentation, length));
    if parameter.default_text.count > 0 and parameter.kind != .boolean and not parameter.secret {
        append(&mut documentation, f" (default {parameter.default_text})");
    }
    if parameter.environment.count > 0 and not line.is_form {
        append(&mut documentation, f" (environment {parameter.environment})");
    }
    if let .some(implied) := parameter.plus {
        append(&mut documentation, f" (+{parameter.name} for {implied})");
    }
    let written := parameter_text(parameter);
    let sign := if parameter.place == .flag { written[0 .. 1] } else { "" };
    let is_explained := parameter.choices |> iter.any(fn(choice) choice.documentation.count > 0);
    let mut names := copied(names_all(sign, "", parameter.aliases), context.temporary);
    push(&mut names, written);
    return .{
        section = name_pick(parameter.section, section),
        name = joined(names.items, ", "),
        documentation = text.trim(documentation.view()),
        choices = if length == .full and is_explained { parameter.choices } else { .{} },
    };
};

/// `name`, where there is one, and each alias, behind `sign`.
const names_all := fn(sign: String, name: String, aliases: Slice(*String)) -> Slice(*String) {
    let mut names: String[] = .{};
    if name.count > 0 {
        push(&mut names, f"{sign}{name}");
    }
    for alias in aliases {
        push(&mut names, f"{sign}{alias}");
    }
    return names.items;
};

/// Every section once, in the order the rows first name them.
const sections_find := fn(rows: Slice(*HelpRow)) -> Slice(*String) {
    let mut sections: String[] = .{};
    for row in rows {
        if not contains(sections.items, row.section) {
            push(&mut sections, row.section);
        }
    }
    return sections.items;
};

// The manual page.

const manual_text := fn(line: *Line) -> String {
    let root := line.node();
    let program := roff_escaped(line.program);
    let summary := roff_escaped(documentation_text(root.documentation, .short));
    let mut out := text.Buffer.create(context.temporary);
    append(&mut out, f".TH \"{program}\" 1 \"\" \"{program} {roff_escaped(root.program.version)}\"\n");
    append(&mut out, f".SH NAME\n{program} \\- {summary}\n");
    manual_command(&mut out, line);
    if root.program.after_help.count > 0 {
        append(&mut out, f".SH NOTES\n.nf\n{roff_escaped(root.program.after_help)}\n.fi\n");
    }
    append(&mut out, f".SH EXIT STATUS\n0 on success, {Usage.exit_code} on a command line it cannot read.\n");
    if root.program.author.count > 0 {
        append(&mut out, f".SH AUTHOR\n{roff_escaped(root.program.author)}\n");
    }
    return out.view();
};

const manual_command := fn(out: *mut text.Buffer, line: *Line)
limit depth 64
{
    let node := line.node();
    let is_root := line.nodes.items.count == 1;
    let usage := text.trim(usage_line(line));
    append(out, if is_root { ".SH SYNOPSIS\n" } else { f".SH {roff_escaped(line.path)}\n" });
    let synopsis := roff_escaped(text.strip_prefix(usage, "usage: ").or(usage));
    append(out, f".B {synopsis}\n");
    append(out, if is_root { ".SH DESCRIPTION\n" } else { ".PP\n" });
    append(out, f"{roff_escaped(documentation_text(node.documentation, .full))}\n");
    let rows := help_rows(line, .full);
    for section in sections_find(rows) {
        append(out, f".SS {roff_escaped(*section)}\n");
        for row in rows |> iter.filter(fn(row) row.section == section) {
            append(out, f".TP\n.B {roff_escaped(row.name)}\n{roff_escaped(row.documentation)}\n");
            for choice in row.choices {
                append(out, f".br\n{roff_escaped(choice.name)}: {roff_escaped(choice.documentation)}\n");
            }
        }
    }
    for command in node.commands {
        if not command.hidden and not command.external {
            manual_command(out, &line_below(line, command));
        }
    }
};

const line_below := fn(line: *Line, command: *Node) -> Line {
    let mut below: Line = .{ program = line.program, path = f"{line.path} {command.name}", is_form = line.is_form };
    for node in line.nodes.items {
        push(&mut below.nodes, *node);
    }
    push(&mut below.nodes, command);
    return below;
};

/// A blank line starts a paragraph, and a line that would read as a request is shielded.
const roff_escaped := fn(part: String) -> String {
    let mut out := text.Buffer.create(context.temporary);
    for (index, written) in text.lines(part) |> iter.enumerate() {
        append(&mut out, if index > 0 { "\n" } else { "" });
        if text.trim(written).count == 0 {
            append(&mut out, ".PP");
            continue;
        }
        append(&mut out, if text.starts_with(written, ".") or text.starts_with(written, "'") { "\\&" } else { "" });
        for character in written {
            switch character {
                case '\\': { append(&mut out, "\\e"); };
                case '-': { append(&mut out, "\\-"); };
                case '"': { append(&mut out, "\\(dq"); };
                case _: { append_character(&mut out, character); };
            }
        }
    }
    return out.view();
};

// Completions. Each script holds one table, from a command's path, or a path and a flag that takes a value, to what
// follows it, and walks the line through it as the parser would.

const CompletionPlace := struct {
    place: String;
    words: Slice(*String);
    hint: Hint = .nothing;
    /// The words a flag takes.
    count: u64 = 1;
};

/// `NAME` stands for the program's name, made an identifier.
const WALK_LINES: String[_] = .{
    "_NAME_walk() {",
    "    local word node='/' flag='' left=0",
    "    for word in \"$@\"; do",
    "        if ((left > 0)); then",
    "            left=$((left - 1))",
    "        elif _NAME_table \"$node $word\"; then",
    "            flag=\"$word\" left=$count",
    "        elif _NAME_table \"${node%/}/$word\"; then",
    "            node=\"${node%/}/$word\"",
    "        fi",
    "    done",
    "    if ((left > 0)); then",
    "        _NAME_table \"$node $flag\"",
    "    else",
    "        _NAME_table \"$node\"",
    "    fi",
    "}",
    "",
};

const BASH_LINES: String[_] = .{
    "_NAME() {",
    "    local -a reply",
    "    local hint pattern count word=\"${COMP_WORDS[COMP_CWORD]}\"",
    "    local -a paths=()",
    "    _NAME_walk \"${COMP_WORDS[@]:1:COMP_CWORD-1}\"",
    "    case \"$hint\" in",
    "        files) mapfile -t paths < <(compgen -f -- \"$word\") ;;",
    "        directories) mapfile -t paths < <(compgen -d -- \"$word\") ;;",
    "        pattern) mapfile -t paths < <(compgen -d -- \"$word\"; compgen -f -X \"!$pattern\" -- \"$word\") ;;",
    "        programs) mapfile -t paths < <(compgen -c -- \"$word\") ;;",
    "        users) mapfile -t paths < <(compgen -u -- \"$word\") ;;",
    "        hosts) mapfile -t paths < <(compgen -A hostname -- \"$word\") ;;",
    "    esac",
    "    local candidate",
    "    COMPREPLY=()",
    "    for candidate in \"${reply[@]}\"; do",
    "        [[ $candidate == \"$word\"* ]] && COMPREPLY+=(\"$candidate\")",
    "    done",
    "    COMPREPLY+=(\"${paths[@]}\")",
    "    [[ $hint == files || $hint == directories || $hint == pattern ]] && compopt -o filenames 2> /dev/null",
    "    return 0",
    "}",
    "",
};

const ZSH_LINES: String[_] = .{
    "_NAME() {",
    "    local -a reply",
    "    local hint pattern count",
    "    _NAME_walk \"${(@Q)words[2,CURRENT-1]}\"",
    "    (( $#reply )) && compadd -- $reply",
    "    case \"$hint\" in",
    "        files) _files ;;",
    "        directories) _files -/ ;;",
    "        pattern) _files -g \"$pattern\" ;;",
    "        programs) _command_names -e ;;",
    "        users) _users ;;",
    "        hosts) _hosts ;;",
    "    esac",
    "    return 0",
    "}",
    "",
};

const NUSHELL_LINES: String[_] = .{
    "    let words = ($context | split row --regex '\\s+')",
    "    mut node = '/'",
    "    mut flag = ''",
    "    mut left = 0",
    "    for word in ($words | skip 1 | drop) {",
    "        let child = ($node | str trim --right --char '/') + '/' + $word",
    "        if $left > 0 {",
    "            $left -= 1",
    "        } else if $\"($node) ($word)\" in $table {",
    "            $flag = $word",
    "            $left = ($table | get $\"($node) ($word)\" | get count)",
    "        } else if $child in $table {",
    "            $node = $child",
    "        }",
    "    }",
    "    let place = if $left > 0 { $table | get $\"($node) ($flag)\" } else { $table | get $node }",
    "    let word = ($words | last)",
    "    if $word =~ '^[-+]' { return $place.words }",
    "    match $place.hint {",
    "        'directories' => { glob $\"($word)*\" --no-file | each {|path| ($path | path relative-to $env.PWD) + '/' } }",
    "        'pattern' => { glob $\"($word)($place.pattern)\" | each {|path| $path | path relative-to $env.PWD } }",
    "        '' => $place.words",
    "        _ => null",
    "    }",
    "}",
    "",
};

const completions_text := fn(line: *Line, shell: Shell) -> String {
    let mut places: CompletionPlace[] = .{};
    let mut root: Line = .{ program = line.program, path = line.program };
    push(&mut root.nodes, *line.nodes.items[0]);
    places_collect(&mut places, &root, "/");
    let mut out := text.Buffer.create(context.temporary);
    let name := identifier_make(line.program);
    let program := quoted(line.program, .shell);
    switch shell {
        case .bash: {
            shell_table(&mut out, name, places.items);
            template_append(&mut out, WALK_LINES[..], name);
            template_append(&mut out, BASH_LINES[..], name);
            append(&mut out, f"complete -F _{name} {program}\n");
        };
        case .zsh: {
            // The line takes no quotes. A name that needs some, which only the file's own name can be, is completed
            // where the script is sourced.
            if is_name(line.program) {
                append(&mut out, f"#compdef {line.program}\n");
            }
            shell_table(&mut out, name, places.items);
            template_append(&mut out, WALK_LINES[..], name);
            template_append(&mut out, ZSH_LINES[..], name);
            // The script is a file of `fpath`, run as the function, or sourced.
            let define := f"compdef _{name} {program}";
            append(&mut out, f"if [[ $funcstack[1] == _{name} ]]; then _{name} \"$@\"; else {define}; fi\n");
        };
        case .nushell: {
            let completer := quoted(f"nu-complete {line.program}", .nushell);
            append(&mut out, f"def {completer} [context: string] {{\n    let table = {{\n");
            for place in places.items {
                let (hint, pattern) := hint_text(place.hint, .nushell);
                let words := f"words: [{words_quoted(place.words, .nushell)}], hint: '{hint}', pattern: {pattern}";
                append(&mut out, f"        {quoted(place.place, .nushell)}: {{ {words}, count: {place.count} }}\n");
            }
            append(&mut out, "    }\n");
            template_append(&mut out, NUSHELL_LINES[..], name);
            // nushell matches a command as typed, so the program is declared with and without its directory.
            let prefixes: String[_] = .{ "", "./" };
            for prefix in prefixes {
                let command := quoted(f"{prefix}{line.program}", .nushell);
                append(&mut out, f"export extern {command} [...words: string@{completer}]\n");
            }
        };
    }
    return out.view();
};

/// An alias of a command is a path of its own, and an alias of a flag a word of its own.
const places_collect := fn(places: *mut CompletionPlace[], line: *Line, path: String)
limit depth 64
{
    let node := line.node();
    let mut words: String[] = .{};
    let mut hint: Hint = .nothing;
    for command in node.commands {
        if command.external {
            continue;
        }
        if not command.hidden {
            push(&mut words, command.name);
        }
        for name in names_all("", command.name, command.aliases) {
            let place := if path == "/" { f"/{*name}" } else { f"{path}/{*name}" };
            places_collect(places, &line_below(line, command), place);
        }
    }
    for parameter in node.parameters {
        if parameter.place != .flag {
            for choice in parameter.choices {
                push(&mut words, choice.name);
            }
            hint = parameter.hint;
        }
    }
    for flag in flags_reached(line) {
        let parameter: *Parameter = *flag;
        let has_plus := parameter.kind == .boolean or parameter.kind == .counter or parameter.plus is .some(_);
        let mut answers: String[] = .{};
        if parameter.kind == .boolean {
            push(&mut answers, "true");
            push(&mut answers, "false");
        }
        for choice in parameter.choices {
            push(&mut answers, choice.name);
        }
        for name in names_all("", parameter.name, parameter.aliases) {
            if has_plus and not parameter.hidden {
                push(&mut words, f"+{*name}");
            }
            if parameter.kind != .counter and not parameter.hidden {
                push(&mut words, f"-{*name}");
            }
            if parameter.kind != .bare {
                let place := f"{path} -{*name}";
                push(places, .{ place, words = answers.items, hint = parameter.hint, count = parameter.count });
            }
        }
    }
    push(places, .{ place = path, words = words.items, hint });
};

/// The table as a `case` that bash and zsh both read.
const shell_table := fn(out: *mut text.Buffer, name: String, places: Slice(*CompletionPlace)) {
    append(out, f"_{name}_table() {{\n    reply=() hint='' pattern='' count=1\n    case \"$1\" in\n");
    for place in places {
        let (hint, pattern) := hint_text(place.hint, .shell);
        let found := f"reply=({words_quoted(place.words, .shell)}) hint='{hint}' pattern={pattern} count={place.count}";
        append(out, f"        {quoted(place.place, .shell)}) {found} ;;\n");
    }
    append(out, "        *) return 1 ;;\n    esac\n}\n\n");
};

/// A hint as the scripts name it, and its pattern in quotes.
const hint_text := fn(hint: Hint, quoting: Quoting) -> (String, String) {
    return switch hint {
        case .automatic, .nothing: { ("", "''") };
        case .files: { ("files", "''") };
        case .directories: { ("directories", "''") };
        case .pattern(glob): { ("pattern", quoted(glob, quoting)) };
        case .programs: { ("programs", "''") };
        case .users: { ("users", "''") };
        case .hosts: { ("hosts", "''") };
    };
};

const words_quoted := fn(words: Slice(*String), quoting: Quoting) -> String {
    let mut written: String[] = .{};
    for word in words {
        push(&mut written, quoted(*word, quoting));
    }
    return joined(written.items, " ");
};

const template_append := fn(out: *mut text.Buffer, lines: Slice(*String), name: String) {
    for line in lines {
        for (index, part) in text.split(*line, "NAME") |> iter.enumerate() {
            append(out, if index > 0 { name } else { "" });
            append(out, part);
        }
        append(out, "\n");
    }
};

const Quoting := enum {
    /// `'...'`, as bash and zsh read it.
    shell;
    /// `$'...'` with control characters as `\u001b`, as bash and zsh read it.
    escaped;
    /// `"..."` with backslash escapes.
    nushell;
};

const quoted := fn(word: String, quoting: Quoting) -> String {
    let mark := if quoting == .nushell { "\"" } else { "'" };
    let mut out := text.Buffer.create(context.temporary);
    if out.reserve(word.count + 3) is .error(_) {
        memory_full();
    }
    append(&mut out, if quoting == .escaped { "$" } else { "" });
    append(&mut out, mark);
    for character in word {
        if quoting == .shell and character == '\'' {
            append(&mut out, "'\\'");
        } else if quoting == .nushell and (character == '"' or character == '\\') {
            append(&mut out, "\\");
        } else if quoting == .escaped and (character == '\'' or character == '\\') {
            append(&mut out, "\\");
        } else if quoting == .escaped and text.is_unprintable(character.value()) {
            append(&mut out, "\\u");
            append(&mut out, f"{character.value():0>4x}");
            continue;
        }
        append_character(&mut out, character);
    }
    append(&mut out, mark);
    return out.view();
};

const identifier_make := fn(word: String) -> String {
    let mut out := text.Buffer.create(context.temporary);
    if out.reserve(word.count) is .error(_) {
        memory_full();
    }
    for character in word {
        let part: char = switch character {
            case 'a' ..= 'z', 'A' ..= 'Z', '0' ..= '9': { character };
            case _: { '_' };
        };
        append_character(&mut out, part);
    }
    return out.view();
};

// Shared.

/// The last part of the path a program was started by, without Windows' `.exe`.
const program_name := fn(program: String) -> String {
    let mut start: u64 = 0;
    for (index, byte) in program.bytes() |> iter.enumerate() {
        if *byte == '/' or *byte == '\\' {
            start = index + 1;
        }
    }
    let name := program[start..];
    return text.strip_suffix(name, ".exe").or(name);
};

const contains := fn(words: Slice(*String), wanted: String) -> b8 {
    return words |> iter.any(fn(word) word == wanted);
};

const copied := fn(words: Slice(*String), memory: *mut arena.Arena) -> String[] {
    let mut copies := list.DynamicArray(String).create(memory);
    for word in words {
        push(&mut copies, *word);
    }
    return copies;
};

const joined := fn(parts: Slice(*String), separator: String) -> String {
    let mut out := text.Buffer.create(context.temporary);
    for (index, part) in parts |> iter.enumerate() {
        append(&mut out, if index > 0 { separator } else { "" });
        append(&mut out, *part);
    }
    return out.view();
};

const append := fn(out: *mut text.Buffer, part: String) {
    if out.write(part) is .error(_) {
        memory_full();
    }
};

const append_character := fn(out: *mut text.Buffer, character: char) {
    if out.write(character) is .error(_) {
        memory_full();
    }
};

const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        memory_full();
    }
};

const one_word := fn(word: String) -> Slice(*String) {
    let words := kept(context.allocator.push_slice(String, 1));
    words[0] = word;
    return words;
};

/// A text that outlives `context.temporary`.
const long_kept := fn(part: String) -> String {
    return kept(part.copy(context.allocator));
};

/// `parse` promises usage errors alone, so running out of memory traps.
const kept := fn(result: Result($T, arena.OutOfMemory)) -> T {
    let .value(value) := result else {
        memory_full();
    };
    return value;
};

const memory_full := fn() -> noreturn {
    meta.trap(.out_of_memory, "the arena of `std/cli` is full");
};
