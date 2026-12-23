//! What a line may go on with: commands, their flags and choices, variables, and what a type offers while the program
//! runs. Commands and variables are shown to who may run or see them. A type of
//! the program that offers words of its own asks `Console.allows` for them.
scope complete;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const cli := scope "std/cli";
const commands := scope "std/console/command";
const iter := scope "std/iter";
const line := scope "std/console/line";
const list := scope "std/list";
const math := scope "std/math";
const names := scope "std/console/name";
const shell := scope "std/console/shell";
const slice := scope "std/slice";
const text := scope "std/text";
const variables := scope "std/console/variable";

/// What a surface shows under a line that is being typed.
pub const Hint := struct {
    candidates: names.Candidates;
    /// The byte of the line the word begins at, in whose place a candidate goes.
    start: u64;
    /// The command the line names, once it does.
    command: ?*commands.Information = .none;
    /// `usage: spawn [-count <u32>] <kind>`, empty before there is a command.
    usage: String = "";
    /// The parameter the word is for.
    parameter: ?*cli.Parameter = .none;
    /// The line names a command that is none, or that this caller may not run.
    is_unknown: b8 = false;
};

/// Everything in it stands as long as `memory` and `source` do.
pub const hint := fn(
    console: shell.Console,
    caller: *calls.Caller,
    source: String,
    memory: *mut arena.Arena,
) -> Result(Hint, line.LineError) {
    let words := line.split(source, memory, true)!;
    let count := words.items.count;
    let prefix := if words.is_open and count > 0 { words.items[count - 1] } else { "" };
    let start := if words.is_open and count > 0 { words.starts[count - 1] } else { source.count };
    let mut found: Hint = .{ candidates = .{ prefix, console, caller }, start };
    if count == 0 or (count == 1 and words.is_open) {
        for command in commands.INFORMATION {
            if not command.hidden and console.allows(caller, .command(command)) {
                found.candidates.offer(command.name, command.documentation);
                for alias in command.aliases {
                    found.candidates.offer(*alias, command.documentation);
                }
            }
        }
        found.is_unknown = prefix.count > 0 and found.candidates.items.count == 0;
        return .value(found);
    }
    let command := commands.find(words.items[0]);
    let .some(known) := command else {
        found.is_unknown = true;
        return .value(found);
    };
    if not console.allows(caller, .command(known)) {
        found.is_unknown = true;
        return .value(found);
    }
    found.command = .some(known);
    found.usage = known.form.usage();
    let ended := if words.is_open { count - 1 } else { count };
    parameter_hint(&mut found, known, words.items[1 .. ended]);
    return .value(found);
};

const parameter_hint := fn(found: *mut Hint, command: *commands.Information, before: Slice(*String)) {
    let prefix := found.candidates.prefix;
    let parameters := command.form.parameters;
    // A flag that takes a value and stands last waits for it.
    if before.count > 0 and let .some(flag) := flag_named(parameters, before[before.count - 1]) {
        if flag.kind is .value {
            found.parameter = .some(flag);
            values_offer(found, command, flag);
            return;
        }
    }
    if text.starts_with(prefix, "-") {
        for parameter in parameters {
            if parameter.place is .flag and not parameter.hidden {
                found.candidates.offer(f"-{parameter.name}", parameter.documentation);
            }
        }
        return;
    }
    let place := positionals_count(parameters, before);
    let mut at: u64 = 0;
    for parameter in parameters {
        if parameter.place is .flag {
            continue;
        }
        if at == place or parameter.place is .verbatim or parameter.repeated {
            found.parameter = .some(parameter);
            values_offer(found, command, parameter);
            return;
        }
        at += 1;
    }
};

const flag_named := fn(parameters: Slice(*cli.Parameter), word: String) -> ?*cli.Parameter {
    let single := text.strip_prefix(word, "-")?;
    let name := text.strip_prefix(single, "-").or(single);
    return parameters
        |> iter.find(
            fn[name](parameter) parameter.place is .flag
                and (parameter.name == name or parameter.aliases |> iter.any(fn[name](alias) *alias == name)),
        );
};

/// How many words before are no flag and no value of one.
const positionals_count := fn(parameters: Slice(*cli.Parameter), before: Slice(*String)) -> u64 {
    let mut count: u64 = 0;
    let mut left: u64 = 0;
    for word in before {
        if left > 0 {
            left -= 1;
        } else if let .some(flag) := flag_named(parameters, *word) {
            left = if flag.kind is .value { flag.count } else { 0 };
        } else {
            count += 1;
        }
    }
    return count;
};

const values_offer := fn(found: *mut Hint, command: *commands.Information, parameter: *cli.Parameter) {
    if parameter.kind is .boolean {
        found.candidates.offer("true");
        found.candidates.offer("false");
    }
    for choice in parameter.choices {
        found.candidates.offer(choice.name, choice.documentation);
    }
    for completer in command.completers {
        if completer.parameter == parameter.name {
            (completer.offer)(&mut found.candidates);
        }
    }
};

/// The type of a variable's name on a line, whose completion is the variables.
pub const VariableName := struct {
    name: String;
};

pub const VariableName.parse := fn(source: String) -> Result(VariableName, union { no_name; }) {
    return if source.count == 0 { .error(.no_name) } else { .value(.{ name = source }) };
};

pub const VariableName.candidates := fn(found: *mut names.Candidates) {
    for variable in variables.INFORMATION {
        if found.console.allows(found.caller, .variable(variable)) {
            found.offer(variable.name, variable.documentation);
        }
    }
};

/// The type of a command's name on a line.
pub const CommandName := struct {
    name: String;
};

pub const CommandName.parse := fn(source: String) -> Result(CommandName, union { no_name; }) {
    return if source.count == 0 { .error(.no_name) } else { .value(.{ name = source }) };
};

pub const CommandName.candidates := fn(found: *mut names.Candidates) {
    for command in commands.INFORMATION {
        if not command.hidden and found.console.allows(found.caller, .command(command)) {
            found.offer(command.name, command.documentation);
        }
    }
};

/// A command `search` found, the best first.
pub const Found := struct {
    command: *commands.Information;
    score: u64;
};

/// The commands `caller` may run whose name has the characters of `query` in order, a run of them and the beginning of a
/// word counting more, and then those whose doc comment holds it.
pub const search := fn(
    console: shell.Console,
    caller: *calls.Caller,
    query: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*Found), arena.OutOfMemory) {
    let mut found: list.DynamicArray(Found) = .create(memory);
    for command in commands.INFORMATION {
        if command.hidden or not console.allows(caller, .command(command)) {
            continue;
        }
        let mut score := score_of(command.name, query);
        for alias in command.aliases {
            score = math.max(score, score_of(*alias, query));
        }
        if score == 0 and text.contains(command.documentation, query) {
            score = 1;
        }
        if score > 0 {
            found.push(.{ command, score })!;
        }
    }
    slice.sort_unstable_by(
        found.items,
        fn(
            left,
            right,
        ) left.score > right.score or (left.score == right.score and left.command.name < right.command.name),
    );
    return .value(found.items);
};

const lower := fn(byte: u8) -> u8 {
    return if text.is_upper(byte) { byte | 0x20 } else { byte };
};

/// 0 where a character is missing.
const score_of := fn(name: String, query: String) -> u64 {
    let wanted := query.bytes();
    let mut next: u64 = 0;
    let mut score: u64 = 10;
    let mut was_hit := false;
    let mut is_start := true;
    for byte in name.bytes() {
        let is_hit := next < wanted.count and lower(*byte) == lower(wanted[next]);
        if is_hit {
            score += 1 + (if was_hit { 3 } else { 0 }) + (if is_start { 5 } else { 0 });
            next += 1;
        }
        was_hit = is_hit;
        is_start = *byte == '_' or *byte == '-';
    }
    return if next == wanted.count { score } else { 0 };
};
