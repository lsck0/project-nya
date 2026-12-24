//! Every command and flag of `nya`, declared once, R-001, and parsed by `std/cli`'s convention, R-178: `-name value`,
//! `+name` setting a boolean, `-/name value` commenting a flag out and `--` passing the rest to the program. Help is
//! generated from the same table.

use std::fmt::Write as _;

use backend::codegen_llvm::TARGETS;
use harness::jobs::THREAD_COUNT_MAX;
use harness::log::Level;
use harness::sim::Environment;

/// What a flag takes after its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FlagValue {
    /// Set by `+name`, or by `-name true` and cleared by `-name false`.
    Boolean,
    /// Any text, shown in help as `<placeholder>`.
    Text(&'static str),
    /// One of the listed words.
    Choice(&'static [&'static str]),
    /// The name of a row of the target table, R-012, shown in help as `<target>`.
    Target,
    /// A whole number of at least 1, shown as `<placeholder>`.
    Count(&'static str),
    /// A `u64`, decimal or `0x` hexadecimal, shown as `<placeholder>`.
    Number(&'static str),
}

pub struct Flag {
    pub name: &'static str,
    pub value: FlagValue,
    pub summary: &'static str,
    /// Left out of help: the compiler's own test flags.
    pub hidden: bool,
    /// Required on the line, a usage error when absent and no environment variable gives it.
    pub required: bool,
    /// The variable read when the line does not give the flag.
    pub environment: Option<&'static str>,
    /// The largest number the flag takes, `None` for any.
    pub maximum: Option<u64>,
    /// The phase that brings the flag when it lands after its command, else `None`.
    pub phase: Option<&'static str>,
    /// The values that land after the flag, each with the phase that brings it.
    pub values_later: &'static [(&'static str, &'static str)],
}

/// A flag of the common case: optional, shown, no variable, landing with its command.
const fn flag(name: &'static str, value: FlagValue, summary: &'static str) -> Flag {
    Flag {
        name,
        value,
        summary,
        hidden: false,
        required: false,
        environment: None,
        maximum: None,
        phase: None,
        values_later: &[],
    }
}

pub struct Positional {
    pub name: &'static str,
    pub required: bool,
    /// Takes every remaining positional argument.
    pub repeated: bool,
}

const fn positional(name: &'static str, required: bool, repeated: bool) -> Positional {
    Positional { name, required, repeated }
}

/// Flags and positionals, by name, of which a line gives at most one; a boolean set to false gives nothing.
pub struct Choice {
    pub names: &'static [&'static str],
    /// One of them must be given.
    pub required: bool,
}

pub struct Command {
    pub name: &'static str,
    pub summary: &'static str,
    pub positionals: &'static [Positional],
    pub flags: &'static [Flag],
    /// The choices R-001's table joins with `|`.
    pub choices: &'static [Choice],
    /// Whether `--` passes the rest of the line to the program.
    pub program_arguments: bool,
    pub hidden: bool,
    /// The phase that brings the command, PROJECT_SPEC, Phases; `None` once it has landed.
    pub phase: Option<&'static str>,
}

pub const FORMATS: &[&str] = &["human", "short", "json"];
pub const LOG_LEVELS: &[&str] = &["error", "warn", "info", "debug", "trace"];
/// The stages whose data `-compiler_dump` prints, R-378.
pub const DUMP_STAGES: &[&str] = &[
    "tokens",
    "syntax",
    "format",
    "load",
    "fold",
    "expand",
    "expansions",
    "check",
    "names",
    "interpret",
    "codegen",
    "bind",
    "llvm",
    "llvm_passes",
    "language_server",
];
pub const MODES: &[&str] = &["debug", "dev", "release", "profile"];
pub const LOG_VARIABLE: &str = "NYA_COMPILER_LOG";

/// The flags every command takes, R-001 and Deterministic simulation in COMPILER_SPEC.
pub const COMMON_FLAGS: &[Flag] = &[
    flag("format", FlagValue::Choice(FORMATS), "the output form: human on a terminal, short otherwise"),
    flag("compiler_trace", FlagValue::Text("file"), "write the compiler's own trace in Chrome's format"),
    Flag {
        environment: Some(LOG_VARIABLE),
        ..flag("compiler_log", FlagValue::Choice(LOG_LEVELS), "the compiler's log level, also NYA_COMPILER_LOG")
    },
    flag("compiler_dump", FlagValue::Choice(DUMP_STAGES), "print a stage's data, one dump event per item"),
    Flag { hidden: true, ..flag("compiler_seed", FlagValue::Number("n"), "run on the SimulatedExecutor from seed n") },
    Flag {
        hidden: true,
        ..flag("compiler_fault", FlagValue::Text("probe"), "panic at the probe, for the crash funnel")
    },
    Flag {
        hidden: true,
        maximum: Some(THREAD_COUNT_MAX as u64),
        ..flag("compiler_threads", FlagValue::Count("n"), "the ThreadExecutor's workers, the host's count by default")
    },
];

const MODE: Flag = Flag {
    values_later: &[("dev", "P1a"), ("profile", "P3")],
    ..flag("mode", FlagValue::Choice(MODES), "the build mode, debug by default")
};
const TARGET: Flag = Flag {
    values_later: &[("x86_64-none", "P5"), ("aarch64-none", "P5"), ("riscv64-none", "P5")],
    ..flag("target", FlagValue::Target, "the target pair, the host's by default")
};
const ONLY: Flag = flag("only", FlagValue::Text("symbol"), "the one stable symbol to run");
const MATCH: Flag = flag("match", FlagValue::Text("text"), "run those whose symbol contains the text");
const PATH: Positional = positional("path", false, false);
const ONLY_OR_MATCH: &[Choice] = &[Choice { names: &["only", "match"], required: false }];

/// The command table of R-001, LANGUAGE_SPEC, The nya command, in its order.
pub const COMMANDS: &[Command] = &[
    Command {
        name: "build",
        summary: "compile to out/bin/<name>",
        positionals: &[PATH],
        flags: &[MODE, TARGET],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "run",
        summary: "build and run, recording every effect with -record",
        positionals: &[PATH],
        flags: &[
            MODE,
            TARGET,
            Flag { phase: Some("P10"), ..flag("record", FlagValue::Text("file"), "record every effect to the file") },
        ],
        choices: &[],
        program_arguments: true,
        hidden: false,
        phase: None,
    },
    Command {
        name: "watch",
        summary: "build, run and patch every saved change in debug and dev",
        positionals: &[PATH],
        flags: &[MODE, TARGET, flag("test", FlagValue::Boolean, "rerun the affected tests after each patch")],
        choices: &[],
        program_arguments: true,
        hidden: false,
        phase: Some("P4"),
    },
    Command {
        name: "check",
        summary: "parse, check, run the @check functions and the message loop",
        positionals: &[PATH],
        flags: &[
            Flag { phase: Some("P2"), ..flag("strict", FlagValue::Boolean, "fail on warnings") },
            Flag { phase: Some("P5"), ..flag("all_targets", FlagValue::Boolean, "check every target pair") },
            Flag { phase: Some("P5"), ..flag("context", FlagValue::Boolean, "list the context fields used") },
        ],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "test",
        summary: "run every #test and doc example, or those -only or -match select",
        positionals: &[PATH],
        flags: &[
            MODE,
            TARGET,
            ONLY,
            MATCH,
            flag("seed", FlagValue::Number("s"), "the one seed to run"),
            flag("seeds", FlagValue::Count("n"), "how many seeds to run"),
            flag("affected", FlagValue::Boolean, "run only the tests an edit reaches"),
            flag("replay", FlagValue::Text("file"), "replay a recorded run"),
            flag("input", FlagValue::Text("file"), "the input a property test replays"),
            flag("reference", FlagValue::Boolean, "run under the interpreter's reference mode"),
            flag("mutants", FlagValue::Boolean, "run the mutation tests"),
        ],
        choices: ONLY_OR_MATCH,
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "fuzz",
        summary: "run property tests coverage guided until a finding or the limit",
        positionals: &[PATH],
        flags: &[
            ONLY,
            flag("duration", FlagValue::Text("d"), "stop after this long"),
            flag("runs", FlagValue::Count("n"), "stop after this many runs"),
        ],
        choices: &[Choice { names: &["duration", "runs"], required: false }],
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "bench",
        summary: "run #bench functions against the last run",
        positionals: &[PATH],
        flags: &[ONLY, MATCH],
        choices: ONLY_OR_MATCH,
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "format",
        summary: "format in place, or fail on a difference; - formats stdin to stdout",
        positionals: &[positional("paths", false, true)],
        flags: &[flag("check", FlagValue::Boolean, "fail on a difference instead of writing")],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "fix",
        summary: "apply every certain edit",
        positionals: &[PATH],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "query",
        summary: "answer a question about the checked program",
        positionals: &[positional("kind", true, false), positional("arguments", false, true)],
        flags: &[flag("at", FlagValue::Text("location"), "the file:line:column the question is about")],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "eval",
        summary: "evaluate one compile time expression in that file's scope",
        positionals: &[positional("expression", true, false)],
        flags: &[Flag { required: true, ..flag("in", FlagValue::Text("file"), "the file whose scope evaluates it") }],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P5"),
    },
    Command {
        name: "doc",
        summary: "print a symbol's signature, documentation and examples, or write HTML to out/doc/",
        positionals: &[positional("symbol", false, false)],
        flags: &[flag("html", FlagValue::Boolean, "write one HTML page per module to out/doc/")],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P2"),
    },
    Command {
        name: "explain",
        summary: "the long explanation of a diagnostic, or every code",
        positionals: &[positional("code", false, false)],
        flags: &[flag("list", FlagValue::Boolean, "every code with its summary")],
        choices: &[Choice { names: &["code", "list"], required: true }],
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "debug",
        summary: "debug adapter, breakpoints, probes and replay",
        positionals: &[PATH],
        flags: &[MODE, TARGET, flag("replay", FlagValue::Text("file"), "replay a recorded run")],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P10"),
    },
    Command {
        name: "crash",
        summary: "render a crash report's frames and locals from the debug file",
        positionals: &[positional("report", true, false)],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P10"),
    },
    Command {
        name: "bind",
        summary: "write the .ni interface of a C header",
        positionals: &[positional("header", true, false)],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "update",
        summary: "move a git import's submodule to the commit its @ names now",
        positionals: &[positional("package", true, false)],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P5"),
    },
    Command {
        name: "lsp",
        summary: "language server over stdio",
        positionals: &[],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "mcp",
        summary: "the query table, check, test and fix over MCP on stdio",
        positionals: &[],
        flags: &[],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P5"),
    },
    Command {
        name: "version",
        summary: "print the version and build metadata, or the shipped skill",
        positionals: &[],
        flags: &[Flag { phase: Some("P5"), ..flag("skill", FlagValue::Boolean, "print the shipped skill") }],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "develop",
        summary: "write a generated benchmark corpus to out/corpus/",
        positionals: &[positional("tool", true, false)],
        flags: &[
            Flag { required: true, ..flag("lines", FlagValue::Count("n"), "the corpus's line count") },
            Flag { required: true, ..flag("seed", FlagValue::Number("s"), "the generator's seed") },
        ],
        choices: &[],
        program_arguments: false,
        hidden: true,
        phase: None,
    },
];

/// A flag's parsed value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Value {
    Boolean(bool),
    Text(String),
    Number(u64),
}

/// One parsed command line.
pub struct Invocation {
    pub command: &'static Command,
    pub positionals: Vec<String>,
    /// The given flags, from the line or the environment, each once.
    values: Vec<(&'static str, Value)>,
    /// The phase of the first given flag that lands after its command.
    flag_phase: Option<&'static str>,
    pub program_arguments: Vec<String>,
}

impl Invocation {
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.values.iter().find(|(known, _)| *known == name).map(|(_, value)| value)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.value(name) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub fn number(&self, name: &str) -> Option<u64> {
        match self.value(name) {
            Some(Value::Number(number)) => Some(*number),
            _ => None,
        }
    }

    pub fn boolean(&self, name: &str) -> bool {
        matches!(self.value(name), Some(Value::Boolean(true)))
    }

    /// The phase this line needs that has not landed: its command's, else that of a flag it gives.
    pub fn phase_needed(&self) -> Option<&'static str> {
        self.command.phase.or(self.flag_phase)
    }

    pub fn log_level(&self) -> Option<Level> {
        self.text("compiler_log").and_then(Level::parse)
    }
}

/// What a command line asks for.
pub enum Parsed {
    /// `-help`: the text to print, exit 0.
    Help(String),
    Run(Invocation),
}

/// A usage error, R-337's exit 2: the message, then the usage line of the command it concerns.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Usage(pub String);

/// One row of the shipped skill's command table, R-324: a command line that runs against an example's directory, its
/// working directory, and what it does.
pub struct SkillCommand {
    pub line: Vec<String>,
    pub summary: String,
}

/// The rows of `skills/nya/SKILL.md`'s command table, generated from `COMMANDS`, R-001, R-324.
pub fn skill_commands() -> Vec<SkillCommand> {
    harness::not_supported("P5")
}

/// The command table as `skills/nya/SKILL.md` holds it, rendered from `skill_commands`, so CI compares the file with
/// the CLI's own table, R-324.
pub fn skill_command_table() -> String {
    harness::not_supported("P5")
}

pub fn command_find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// Parses `arguments`, the line without the program name; a flag the line leaves out is read from its variable.
pub fn parse(arguments: &[String], environment: &dyn Environment) -> Result<Parsed, Usage> {
    let Some((name, rest)) = arguments.split_first() else {
        return Err(Usage(format!("no command given\n\n{}", help_general())));
    };
    if name == "-help" {
        return Ok(Parsed::Help(help_general()));
    }
    let Some(command) = command_find(name) else {
        let names = COMMANDS.iter().filter(|command| !command.hidden).map(|command| command.name);
        return Err(Usage(format!("unknown command `{name}`{}\n\n{}", suggestion(name, names), help_general())));
    };
    let mut parser = Parser { command, values: Vec::new(), flag_phase: None, positionals: Vec::new() };
    let mut program_arguments = Vec::new();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            if !command.program_arguments {
                return Err(parser.usage("passes no arguments to a program after `--`".to_owned()));
            }
            program_arguments = words.by_ref().cloned().collect();
        } else if word == "-help" {
            return Ok(Parsed::Help(help_command(command)));
        } else if let Some(name) = word.strip_prefix("-/") {
            let flag = parser.flag_find(name)?;
            parser.value_take(flag, &mut words)?;
        } else if let Some(name) = word.strip_prefix('+') {
            let flag = parser.flag_find(name)?;
            if flag.value != FlagValue::Boolean {
                return Err(parser.usage(format!("`+{name}` sets a boolean, and -{name} takes a value")));
            }
            parser.value_set(flag, Value::Boolean(true))?;
        } else if let Some(name) = word.strip_prefix('-').filter(|name| !name.is_empty()) {
            let flag = parser.flag_find(name)?;
            let value = parser.value_take(flag, &mut words)?;
            parser.value_set(flag, value)?;
        } else {
            parser.positionals.push(word.clone());
        }
    }
    parser.finish(environment, program_arguments).map(Parsed::Run)
}

struct Parser {
    command: &'static Command,
    values: Vec<(&'static str, Value)>,
    flag_phase: Option<&'static str>,
    positionals: Vec<String>,
}

impl Parser {
    fn usage(&self, message: String) -> Usage {
        Usage(format!("nya {}: {message}\nusage: {}", self.command.name, usage_line(self.command)))
    }

    fn flags(&self) -> impl Iterator<Item = &'static Flag> + use<> {
        self.command.flags.iter().chain(COMMON_FLAGS)
    }

    fn flag_find(&self, name: &str) -> Result<&'static Flag, Usage> {
        if let Some(flag) = self.flags().find(|flag| flag.name == name) {
            return Ok(flag);
        }
        let names = self.flags().filter(|flag| !flag.hidden).map(|flag| flag.name);
        Err(self.usage(format!("unknown flag `{name}`{}", suggestion(name, names))))
    }

    /// Reads the flag's value from the next word and checks it against the flag.
    fn value_take<'line>(&self, flag: &Flag, words: &mut impl Iterator<Item = &'line String>) -> Result<Value, Usage> {
        let name = flag.name;
        let Some(text) = words.next() else {
            return Err(match flag.value {
                FlagValue::Boolean => self.usage(format!("-{name} alone sets nothing: write +{name}")),
                _ => self.usage(format!("-{name} takes a value: -{name} {}", value_shown(flag.value))),
            });
        };
        value_check(flag, text).map_err(|message| self.usage(message))
    }

    /// Whether the line gives the positional or flag `name`.
    fn gives(&self, name: &str) -> bool {
        match self.command.positionals.iter().position(|positional| positional.name == name) {
            Some(index) => self.positionals.len() > index,
            None => self.values.iter().any(|(known, value)| *known == name && *value != Value::Boolean(false)),
        }
    }

    fn value_set(&mut self, flag: &'static Flag, value: Value) -> Result<(), Usage> {
        if self.values.iter().any(|(known, _)| *known == flag.name) {
            return Err(self.usage(format!("-{} is given twice", flag.name)));
        }
        if self.flag_phase.is_none() {
            let word_phase = match &value {
                Value::Text(text) => flag.values_later.iter().find(|(word, _)| word == text).map(|(_, phase)| *phase),
                Value::Number(_) | Value::Boolean(_) => None,
            };
            self.flag_phase = flag.phase.or(word_phase);
        }
        self.values.push((flag.name, value));
        Ok(())
    }

    /// Fills absent flags from their variables, then checks positionals, required flags and choices.
    fn finish(mut self, environment: &dyn Environment, program_arguments: Vec<String>) -> Result<Invocation, Usage> {
        for flag in self.flags() {
            let Some(variable) = flag.environment else { continue };
            if self.values.iter().any(|(known, _)| *known == flag.name) {
                continue;
            }
            let Some(text) = environment.variable(variable) else { continue };
            let value = value_check(flag, &text).map_err(|message| self.usage(format!("{variable}: {message}")))?;
            self.values.push((flag.name, value));
        }
        let declared = self.command.positionals;
        let repeated = declared.last().is_some_and(|positional| positional.repeated);
        if !repeated && self.positionals.len() > declared.len() {
            let extra = &self.positionals[declared.len()];
            return Err(self.usage(format!("takes no further argument, and `{extra}` is one")));
        }
        if let Some(missing) = declared.iter().skip(self.positionals.len()).find(|positional| positional.required) {
            return Err(self.usage(format!("needs its <{}>", missing.name)));
        }
        for flag in self.command.flags.iter().filter(|flag| flag.required) {
            if !self.values.iter().any(|(known, _)| *known == flag.name) {
                return Err(self.usage(format!("needs -{} {}", flag.name, value_shown(flag.value))));
            }
        }
        for choice in self.command.choices {
            let given: Vec<String> = choice
                .names
                .iter()
                .filter(|name| self.gives(name))
                .map(|name| member_written(self.command, name))
                .collect();
            if given.len() > 1 {
                return Err(self.usage(format!("takes at most one of {}", given.join(" and "))));
            }
            if choice.required && given.is_empty() {
                let names: Vec<String> = choice.names.iter().map(|name| member_written(self.command, name)).collect();
                return Err(self.usage(format!("needs one of {}", names.join(" or "))));
            }
        }
        Ok(Invocation {
            command: self.command,
            positionals: self.positionals,
            values: self.values,
            flag_phase: self.flag_phase,
            program_arguments,
        })
    }
}

fn value_check(flag: &Flag, text: &str) -> Result<Value, String> {
    let name = flag.name;
    match flag.value {
        FlagValue::Boolean => match text {
            "true" => Ok(Value::Boolean(true)),
            "false" => Ok(Value::Boolean(false)),
            _ => Err(format!("-{name} is true or false, and `{text}` is neither; +{name} sets it")),
        },
        FlagValue::Text(_) => Ok(Value::Text(text.to_owned())),
        FlagValue::Choice(choices) => word_check(name, text, choices),
        FlagValue::Target => {
            let later = flag.values_later.iter().map(|(word, _)| *word);
            word_check(name, text, &TARGETS.iter().map(|target| target.name).chain(later).collect::<Vec<_>>())
        }
        FlagValue::Count(_) => match (text.parse::<u64>(), flag.maximum) {
            (Ok(count), Some(maximum)) if count > maximum => {
                Err(format!("-{name} is at most {maximum}, and `{text}` is more"))
            }
            (Ok(count), _) if count >= 1 => Ok(Value::Number(count)),
            _ => Err(format!("-{name} is a whole number of at least 1, and `{text}` is not")),
        },
        FlagValue::Number(_) => {
            let parsed = match text.strip_prefix("0x") {
                Some(hexadecimal) => u64::from_str_radix(hexadecimal, 16),
                None => text.parse(),
            };
            parsed.map(Value::Number).map_err(|_| format!("-{name} is a u64, decimal or 0x hexadecimal, not `{text}`"))
        }
    }
}

/// `text` when it is one of `choices`, else the message naming them all.
fn word_check(name: &str, text: &str, choices: &[&str]) -> Result<Value, String> {
    if choices.contains(&text) {
        return Ok(Value::Text(text.to_owned()));
    }
    let names = choices.join(", ");
    Err(format!("-{name} is one of {names}, and `{text}` is none{}", suggestion(text, choices.iter().copied())))
}

fn value_shown(value: FlagValue) -> String {
    match value {
        FlagValue::Boolean => "true|false".to_owned(),
        FlagValue::Text(placeholder) | FlagValue::Count(placeholder) | FlagValue::Number(placeholder) => {
            format!("<{placeholder}>")
        }
        FlagValue::Choice(choices) => choices.join("|"),
        FlagValue::Target => "<target>".to_owned(),
    }
}

/// `; did you mean `x`?` for the closest of `candidates` within a third of the word's length, else nothing.
fn suggestion<'name>(word: &str, candidates: impl IntoIterator<Item = &'name str>) -> String {
    let limit = word.chars().count().div_ceil(3).max(1);
    let closest = candidates
        .into_iter()
        .map(|candidate| (edit_distance(word, candidate), candidate))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance);
    closest.map_or_else(String::new, |(_, candidate)| format!("; did you mean `{candidate}`?"))
}

/// Levenshtein distance over characters.
fn edit_distance(first: &str, second: &str) -> usize {
    let second: Vec<char> = second.chars().collect();
    let mut row: Vec<usize> = (0..=second.len()).collect();
    for (index, first_char) in first.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = index + 1;
        for (position, second_char) in second.iter().enumerate() {
            let above = row[position + 1];
            let substitution = diagonal + usize::from(first_char != *second_char);
            row[position + 1] = substitution.min(above + 1).min(row[position] + 1);
            diagonal = above;
        }
    }
    row[second.len()]
}

/// `nya check [path] [+strict]`, the shown flags of the command alone, the members of a choice joined by `|` where the
/// first of them stands.
pub fn usage_line(command: &Command) -> String {
    let mut line = format!("nya {}", command.name);
    let positionals = command.positionals.iter().map(|positional| {
        let dots = if positional.repeated { " ..." } else { "" };
        (positional.name, positional.required, positional.name.to_owned(), dots)
    });
    let shown = command.flags.iter().filter(|flag| !flag.hidden);
    let flags = shown.map(|flag| (flag.name, flag.required, flag_written(flag), ""));
    for (index, (name, required, written, dots)) in positionals.chain(flags).enumerate() {
        let is_positional = index < command.positionals.len();
        let _ = match command.choices.iter().find(|choice| choice.names.contains(&name)) {
            Some(choice) if choice.names[0] != name => continue,
            Some(choice) => {
                let members: Vec<String> = choice.names.iter().map(|name| member_written(command, name)).collect();
                let members = members.join(" | ");
                if choice.required { write!(line, " {members}") } else { write!(line, " [{members}]") }
            }
            None if !required => write!(line, " [{written}]{dots}"),
            None if is_positional => write!(line, " <{written}>{dots}"),
            None => write!(line, " {written}"),
        };
    }
    if command.program_arguments {
        line.push_str(" [-- arguments]");
    }
    line
}

/// A member of a choice as the line gives it, `<code>` or `+list`.
fn member_written(command: &Command, name: &str) -> String {
    let flag = command.flags.iter().find(|flag| flag.name == name);
    flag.map_or_else(|| format!("<{name}>"), flag_written)
}

fn flag_written(flag: &Flag) -> String {
    match flag.value {
        FlagValue::Boolean => format!("+{}", flag.name),
        value => format!("-{} {}", flag.name, value_shown(value)),
    }
}

/// Every shown command's usage line and summary.
pub fn help_general() -> String {
    let mut help = String::from("nya, the nya toolchain\n\ncommands:\n");
    for command in COMMANDS.iter().filter(|command| !command.hidden) {
        let _ = writeln!(help, "  {}\n      {}", usage_line(command), command.summary);
    }
    help.push_str("\nflags of every command:\n");
    flags_write(&mut help, COMMON_FLAGS);
    help.push_str("\n-help after a command prints its own flags\n");
    help
}

/// The command's usage line, summary and shown flags, its own and the common ones.
pub fn help_command(command: &Command) -> String {
    let mut help = format!("{}\n\n{}\n", usage_line(command), command.summary);
    if !command.flags.is_empty() {
        help.push_str("\nflags:\n");
        flags_write(&mut help, command.flags);
    }
    help.push_str("\nflags of every command:\n");
    flags_write(&mut help, COMMON_FLAGS);
    help
}

fn flags_write(help: &mut String, flags: &[Flag]) {
    for flag in flags.iter().filter(|flag| !flag.hidden) {
        let _ = writeln!(help, "  {:<32} {}", flag_written(flag), flag.summary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness::sim::SimulatedEnvironment;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn parsed(line: &str) -> Result<Invocation, Usage> {
        let environment = SimulatedEnvironment::new(Vec::new(), Vec::new(), 1);
        match parse(&words(line), &environment)? {
            Parsed::Run(invocation) => Ok(invocation),
            Parsed::Help(_) => Err(Usage("help".to_owned())),
        }
    }

    #[test]
    fn table_declares_each_command_and_flag_once() {
        for (index, command) in COMMANDS.iter().enumerate() {
            assert!(COMMANDS[..index].iter().all(|earlier| earlier.name != command.name), "{}", command.name);
            let positionals = command.positionals.iter().map(|positional| positional.name);
            let flags = command.flags.iter().chain(COMMON_FLAGS).map(|flag| flag.name);
            let names: Vec<&str> = positionals.chain(flags).collect();
            for (position, name) in names.iter().enumerate() {
                assert!(!names[..position].contains(name), "nya {} declares {name} twice", command.name);
            }
            for name in command.choices.iter().flat_map(|choice| choice.names) {
                assert!(names.contains(name), "nya {} chooses the undeclared {name}", command.name);
            }
        }
    }

    #[test]
    fn explain_takes_a_code_or_the_list_and_nothing_else() {
        assert_eq!(parsed("explain N0001").expect("a code").positionals, ["N0001"]);
        assert!(parsed("explain +list").expect("the list").boolean("list"));
        assert_eq!(parsed("explain N0001 -list false").expect("no list").positionals, ["N0001"]);
        for (line, message) in [
            ("explain N0001 +list", "nya explain: takes at most one of <code> and +list\n"),
            ("explain", "nya explain: needs one of <code> or +list\n"),
            ("explain -list false", "nya explain: needs one of <code> or +list\n"),
            ("explain +instances", "nya explain: unknown flag `instances`"),
        ] {
            let usage = parsed(line).err().unwrap_or_else(|| panic!("nya {line} is a usage error"));
            assert!(usage.0.starts_with(message), "{}", usage.0);
            assert!(usage.0.ends_with("\nusage: nya explain <code> | +list"), "{}", usage.0);
        }
        let choice = parsed("bench -only a -match b").err().expect("two of one choice");
        assert_eq!(
            choice.0,
            "nya bench: takes at most one of -only <symbol> and -match <text>\n\
             usage: nya bench [path] [-only <symbol> | -match <text>]"
        );
    }

    #[test]
    fn flag_forms_parse_by_r178() {
        let invocation = parsed("check main.nl -format json -/compiler_log nonsense_is_checked").err();
        assert!(invocation.is_some(), "a commented flag's value is still checked");
        let invocation = parsed("check main.nl -format json -/compiler_log debug").expect("parses");
        assert_eq!(invocation.text("format"), Some("json"));
        assert_eq!(invocation.text("compiler_log"), None, "a commented flag is ignored");
        assert_eq!(invocation.positionals, ["main.nl"]);
        let invocation = parsed("run main.nl -mode dev -- -mode release +x").expect("parses");
        assert_eq!(invocation.program_arguments, ["-mode", "release", "+x"]);
        assert_eq!(invocation.text("mode"), Some("dev"));
        let invocation = parsed("check main.nl -compiler_seed 0x10 -compiler_threads 3").expect("parses");
        assert_eq!(invocation.number("compiler_seed"), Some(16));
        assert_eq!(invocation.number("compiler_threads"), Some(3));
    }

    #[test]
    fn booleans_set_by_plus_and_by_value() {
        assert!(parsed("doc +html").expect("parses").boolean("html"));
        assert!(!parsed("doc -html false").expect("parses").boolean("html"));
        let alone = parsed("doc -html").err().expect("a bare boolean is a usage error");
        assert!(alone.0.contains("+html"), "{}", alone.0);
        assert!(parsed("check +format").is_err(), "+ sets only a boolean");
    }

    #[test]
    fn usage_errors_name_what_is_wrong() {
        assert!(parsed("frobnicate").err().expect("unknown").0.contains("unknown command"));
        assert!(parsed("chek x").err().expect("unknown").0.contains("did you mean `check`"));
        assert!(parsed("check x -formt json").err().expect("unknown").0.contains("did you mean `format`"));
        assert!(parsed("check x -format json -format short").err().expect("twice").0.contains("twice"));
        assert!(parsed("check a b").err().expect("extra").0.contains("`b`"));
        assert!(parsed("check x -- y").is_err(), "check passes nothing to a program");
        assert!(parsed("eval 1").err().expect("required").0.contains("-in"));
        assert!(parsed("crash").err().expect("required").0.contains("<report>"));
        assert!(
            parsed("test -only a -match b")
                .err()
                .expect("exclusive")
                .0
                .contains("at most one of -only <symbol> and -match")
        );
        assert!(parsed("explain N0001 +list").err().expect("exclusive").0.contains("at most one of <code> and +list"));
        assert!(parsed("explain N0001").is_ok() && parsed("explain +list").is_ok());
        assert!(parsed("explain N0001 -list false").is_ok(), "a flag set to false chooses nothing");
        assert!(parsed("run x -target x86_64-nowhere").err().expect("no pair").0.contains("-target is one of"));
        assert!(parsed("run x -target x86_64-lunix").err().expect("no pair").0.contains("mean `x86_64-linux`"));
        assert_eq!(parsed("debug x -target aarch64-linux").expect("a pair").text("target"), Some("aarch64-linux"));
        assert!(parsed("check x -compiler_threads 0").is_err());
        assert!(parsed(&format!("check x -compiler_threads {THREAD_COUNT_MAX}")).is_ok());
        assert!(parsed("check x -compiler_threads 256").err().expect("too many").0.contains("at most 255"));
        assert!(parsed(&format!("check x -compiler_threads {}", u64::MAX)).err().expect("too many").0.contains("255"));
        assert!(parsed("").err().expect("empty").0.contains("no command"));
        for pair in ["x86_64-macos", "x86_64-nowhere", "aarch64", "wasm64-linux", "riscv64-windows"] {
            let error = parsed(&format!("build x -target {pair}")).err().expect("no pair of R-012").0;
            assert!(error.contains(pair), "{error}");
            assert!(TARGETS.iter().all(|target| error.contains(target.name)), "it names every valid pair: {error}");
            assert!(error.contains("riscv64-none"), "a pair of a later phase is valid too: {error}");
        }
    }

    #[test]
    fn phases_come_from_the_command_then_its_flags() {
        assert_eq!(parsed("check x").expect("parses").phase_needed(), None);
        assert_eq!(parsed("check x +strict").expect("parses").phase_needed(), Some("P2"));
        assert_eq!(parsed("version +skill").expect("parses").phase_needed(), Some("P5"));
        assert_eq!(parsed("build").expect("parses").phase_needed(), None);
        for (mode, phase) in [("debug", None), ("dev", Some("P1a")), ("release", None), ("profile", Some("P3"))] {
            assert_eq!(parsed(&format!("build x -mode {mode}")).expect("parses").phase_needed(), phase, "{mode}");
        }
        assert_eq!(parsed("build x -mode debug -target wasm64-web").expect("parses").phase_needed(), None);
        assert_eq!(parsed("build x -target x86_64-none").expect("parses").phase_needed(), Some("P5"));
        assert_eq!(parsed("lsp").expect("parses").phase_needed(), None);
    }

    #[test]
    fn log_level_falls_back_to_its_variable() {
        let environment = SimulatedEnvironment::new(Vec::new(), vec![(LOG_VARIABLE.to_owned(), "debug".to_owned())], 1);
        let Ok(Parsed::Run(invocation)) = parse(&words("version"), &environment) else { panic!("parses") };
        assert_eq!(invocation.log_level(), Some(Level::Debug));
        let Ok(Parsed::Run(invocation)) = parse(&words("version -compiler_log error"), &environment) else {
            panic!("parses")
        };
        assert_eq!(invocation.log_level(), Some(Level::Error), "the line wins over the variable");
        let environment = SimulatedEnvironment::new(Vec::new(), vec![(LOG_VARIABLE.to_owned(), "loud".to_owned())], 1);
        assert!(parse(&words("version"), &environment).is_err());
    }

    #[test]
    fn help_lists_shown_commands_and_flags_only() {
        let general = help_general();
        assert!(general.contains("nya check [path] [+strict] [+all_targets] [+context]"), "{general}");
        assert!(general.contains("nya eval <expression> -in <file>"), "{general}");
        assert!(!general.contains("develop"), "a hidden command stays out of help");
        assert!(!general.contains("compiler_seed"), "a hidden flag stays out of help");
        let environment = SimulatedEnvironment::new(Vec::new(), Vec::new(), 1);
        let Ok(Parsed::Help(help)) = parse(&words("run -help"), &environment) else { panic!("help") };
        assert!(help.starts_with("nya run [path] [-mode debug|dev|release|profile] [-target <target>]"), "{help}");
    }

    #[test]
    fn edit_distance_counts_single_edits() {
        assert_eq!(edit_distance("check", "check"), 0);
        assert_eq!(edit_distance("chek", "check"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }
}
