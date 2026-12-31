//! Every command and flag of `nya`, declared once, R-001, and parsed by `std/cli`'s convention, R-178: `-name value`,
//! `+name` setting a boolean, `-/name value` commenting a flag out and `--` passing the rest to the program. Help is
//! generated from the same table.
//!
//! A command that builds or checks a program hands what is neither the path nor a flag of `nya` to the build program,
//! R-440: `nya build release`. Until P5 runs one, the words of the default program stand here, `std/build/default.nl`'s,
//! and `Invocation::words_check` reads the line as it does.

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

/// A word the default build program takes after a command, `nya build release`. `is_kind` says it is a kind of build,
/// of which a line names one, and `phase` the phase that brings the word when it lands after its command.
#[derive(Clone, Copy)]
pub struct Word {
    pub name: &'static str,
    pub summary: &'static str,
    pub is_kind: bool,
    pub phase: Option<&'static str>,
}

const fn kind_word_new(name: &'static str, summary: &'static str) -> Word {
    Word { name, summary, is_kind: true, phase: None }
}

const fn plain_word_new(name: &'static str, summary: &'static str) -> Word {
    Word { name, summary, is_kind: false, phase: None }
}

pub struct Command {
    pub name: &'static str,
    pub summary: &'static str,
    pub positionals: &'static [Positional],
    pub words: &'static [Word],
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

// temporary(default_words): until P5
// The words of `std/build/default.nl`, which no interpreter runs yet; a test of R-440 holds the two to the same names.
const DEBUG: Word = kind_word_new("debug", "quick to build, every check and the debugger's data; what no word means");
const DEV: Word = kind_word_new("dev", "optimized lightly, to run while working on it");
const RELEASE: Word = kind_word_new("release", "optimized whole, what is shipped");
const PROFILE: Word =
    Word { phase: Some("P3"), ..kind_word_new("profile", "as release, writing its trace to out/profile/") };
const KINDS: &[Word] = &[DEBUG, DEV, RELEASE, PROFILE];
const CHECK_WORDS: &[Word] = &[
    DEBUG,
    DEV,
    Word { phase: Some("P2"), ..kind_word_new("release", "what is shipped, failing on a warning") },
    PROFILE,
];
const WATCH_WORDS: &[Word] =
    &[DEBUG, DEV, RELEASE, PROFILE, plain_word_new("test", "rerun the affected tests after each patch")];
/// Without a kind `nya test`, `fuzz` and `bench` build in the mode of their name, R-134.
const TEST_KIND: Word = kind_word_new("debug", "as nya build debug, in place of the command's own mode");
const TEST_WORDS: &[Word] = &[
    TEST_KIND,
    DEV,
    RELEASE,
    PROFILE,
    Word { phase: Some("P7"), ..kind_word_new("coverage", "counting the lines the tests run") },
    Word {
        phase: Some("P7"),
        ..plain_word_new("affected", "only the tests that reach what changed since the last run")
    },
    Word { phase: Some("P7"), ..plain_word_new("reference", "in the interpreter's reference mode") },
    Word { phase: Some("P7"), ..plain_word_new("mutants", "test the tests with mutations of the code") },
];
const RUN_KINDS: &[Word] = &[TEST_KIND, DEV, RELEASE, PROFILE];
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
        words: KINDS,
        flags: &[TARGET],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "run",
        summary: "build and run",
        positionals: &[PATH],
        words: KINDS,
        flags: &[TARGET],
        choices: &[],
        program_arguments: true,
        hidden: false,
        phase: None,
    },
    Command {
        name: "watch",
        summary: "build, run and patch every saved change in debug and dev",
        positionals: &[PATH],
        words: WATCH_WORDS,
        flags: &[TARGET],
        choices: &[],
        program_arguments: true,
        hidden: false,
        phase: Some("P4"),
    },
    Command {
        name: "check",
        summary: "parse, check, run the @check functions and the message loop",
        positionals: &[PATH],
        words: CHECK_WORDS,
        flags: &[TARGET],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "test",
        summary: "run every #test and doc example, or those -only or -match select",
        positionals: &[PATH],
        words: TEST_WORDS,
        flags: &[
            TARGET,
            ONLY,
            MATCH,
            flag("check", FlagValue::Boolean, "mark nothing, and fail on a passing test without a mark"),
            Flag { phase: Some("P7"), ..flag("seed", FlagValue::Number("s"), "the one seed to run") },
            Flag { phase: Some("P7"), ..flag("replay", FlagValue::Text("file"), "replay a recorded run") },
            Flag { phase: Some("P7"), ..flag("input", FlagValue::Text("file"), "the input a property test replays") },
        ],
        choices: ONLY_OR_MATCH,
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "fuzz",
        summary: "run property tests coverage guided until a finding or the limit",
        positionals: &[PATH],
        words: RUN_KINDS,
        flags: &[ONLY],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "bench",
        summary: "run #bench functions against the last run",
        positionals: &[PATH],
        words: RUN_KINDS,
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
        words: &[],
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
        words: &[],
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
        words: &[],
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
        words: &[],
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
        words: &[],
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
        words: &[],
        flags: &[flag("list", FlagValue::Boolean, "every code with its summary")],
        choices: &[Choice { names: &["code", "list"], required: true }],
        program_arguments: false,
        hidden: false,
        phase: Some("P7"),
    },
    Command {
        name: "debug",
        summary: "debug adapter, breakpoints and probes; record a run's every effect, or replay one",
        positionals: &[PATH],
        words: KINDS,
        flags: &[
            TARGET,
            flag("record", FlagValue::Text("file"), "run without an adapter, recording every effect to the file"),
            flag("replay", FlagValue::Text("file"), "replay a recorded run"),
        ],
        choices: &[Choice { names: &["record", "replay"], required: false }],
        program_arguments: true,
        hidden: false,
        phase: Some("P10"),
    },
    Command {
        name: "crash",
        summary: "render a crash report's frames and locals from the debug file",
        positionals: &[positional("report", true, false)],
        words: &[],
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
        words: &[],
        flags: &[flag(
            "name",
            FlagValue::Text("scope"),
            "the interface's scope and file, by default the header's name",
        )],
        choices: &[],
        program_arguments: false,
        hidden: false,
        phase: None,
    },
    Command {
        name: "update",
        summary: "move a git import's submodule to the commit its @ names now",
        positionals: &[positional("package", true, false)],
        words: &[],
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
        words: &[],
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
        words: &[],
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
        words: &[],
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
        words: &[],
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
    pub build_arguments: Vec<String>,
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

    /// The phase that brings what a word of the default build program on this line asks for.
    pub fn word_phase_needed(&self) -> Option<&'static str> {
        self.words().find_map(|word| word.phase)
    }

    /// The words of the default build program the line gives.
    fn words(&self) -> impl Iterator<Item = &'static Word> + '_ {
        let known = self.command.words;
        self.build_arguments.iter().filter_map(|argument| known.iter().find(|word| word.name == argument))
    }

    /// The kind of build the line names, `None` for the command's own.
    pub fn kind_named(&self) -> Option<&'static str> {
        self.words().find(|word| word.is_kind).map(|word| word.name)
    }

    // temporary(default_words): until P5
    /// Reads what the line gives the build program as the default one does: each argument is a word it knows, and at
    /// most one of them a kind of build.
    pub fn words_check(&self) -> Result<(), Usage> {
        for argument in &self.build_arguments {
            if !self.command.words.iter().any(|word| word.name == argument) {
                return Err(usage(self.command, self.argument_refusal(argument)));
            }
        }
        let mut kinds = self.words().filter(|word| word.is_kind).map(|word| word.name);
        let Some(first) = kinds.next() else {
            return Ok(());
        };
        let Some(second) = kinds.next() else {
            return Ok(());
        };
        Err(usage(self.command, format!("takes one kind of build, and `{first}` and `{second}` are two")))
    }

    /// What is wrong with an argument the default build program does not know.
    fn argument_refusal(&self, argument: &str) -> String {
        let command = self.command;
        if let Some(name) = argument.strip_prefix(['-', '+']).filter(|name| !name.is_empty()) {
            let name = name.trim_start_matches('/');
            let advice = self.flag_moved(name).unwrap_or_else(|| {
                let flags = command.flags.iter().chain(COMMON_FLAGS).filter(|flag| !flag.hidden);
                suggestion(name, flags.map(|flag| flag.name))
            });
            return format!("unknown flag `{name}`{advice}");
        }
        if is_path(argument) {
            return match self.positionals.first() {
                Some(path) => format!("takes one path, and `{argument}` stands beside `{path}`"),
                None => format!("a path stands first, before `{}`", self.build_arguments[0]),
            };
        }
        let names: Vec<&str> = command.words.iter().map(|word| word.name).collect();
        let near = suggestion(argument, names.iter().copied());
        format!(
            "the default build program knows no word `{argument}`{near}\nit knows {}; a path ends in .nl, holds a / or \
             is .",
            names.join(", ")
        )
    }

    /// Where a flag that `nya` took before the build program read the line has gone, `None` for any other.
    fn flag_moved(&self, name: &str) -> Option<String> {
        let word_line = |word: &str| {
            let mut arguments = self.positionals.iter().chain(&self.build_arguments);
            let path = arguments.find(|argument| is_path(argument)).map_or(String::new(), |path| format!("{path} "));
            format!("; a word says it: nya {} {path}{word}", self.command.name)
        };
        if self.command.words.iter().any(|word| word.name == name) {
            return Some(word_line(name));
        }
        if name == "mode" {
            return Some(word_line(self.kind_named().unwrap_or("release")));
        }
        if name == "strict" && self.command.name == "check" {
            return Some(word_line("release"));
        }
        let moved = MOVED_FLAGS.iter().find(|moved| moved.command == self.command.name && moved.name == name)?;
        Some(format!("; {}", moved.advice))
    }

    pub fn log_level(&self) -> Option<Level> {
        self.text("compiler_log").and_then(Level::parse)
    }
}

/// A flag of `command` that no word replaced, and where what it did stands now.
struct MovedFlag {
    command: &'static str,
    name: &'static str,
    advice: &'static str,
}

const fn moved_flag_new(command: &'static str, name: &'static str, advice: &'static str) -> MovedFlag {
    MovedFlag { command, name, advice }
}

const TEST_ADVICE: &str = "`build.test` in build.nl states it";
const FUZZ_ADVICE: &str = "`build.fuzz` in build.nl states it";
const MOVED_FLAGS: &[MovedFlag] = &[
    moved_flag_new("run", "record", "nya debug -record <file> records a run"),
    moved_flag_new(
        "check",
        "all_targets",
        "`build.check` in build.nl states the targets to check, and -target names one",
    ),
    moved_flag_new("check", "context", "nya query context lists the context fields"),
    moved_flag_new("test", "seeds", TEST_ADVICE),
    moved_flag_new("test", "timeout", TEST_ADVICE),
    moved_flag_new("test", "jobs", TEST_ADVICE),
    moved_flag_new("fuzz", "duration", FUZZ_ADVICE),
    moved_flag_new("fuzz", "runs", FUZZ_ADVICE),
];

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

/// Whether an argument is written as a path and not as a word of the build program: it ends in one of the toolchain's
/// extensions, holds a separator or is `.` or `..`, R-001.
fn is_path(argument: &str) -> bool {
    let is_source = [".nl", ".ni", ".nc", ".ns"].iter().any(|extension| argument.ends_with(extension));
    is_source || argument.contains(['/', '\\']) || matches!(argument, "." | "..")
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
    let mut parser =
        Parser { command, values: Vec::new(), flag_phase: None, positionals: Vec::new(), build_arguments: Vec::new() };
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
        } else if let Some(written) = flag_written_form(word) {
            let Some(flag) = parser.flags().find(|flag| flag.name == written.name) else {
                if command.words.is_empty() {
                    return Err(parser.flag_unknown(written.name));
                }
                parser.build_arguments.push(word.clone());
                continue;
            };
            match written.form {
                FlagForm::Commented => {
                    parser.value_take(flag, &mut words)?;
                }
                FlagForm::Plus => {
                    if flag.value != FlagValue::Boolean {
                        let name = written.name;
                        return Err(parser.usage(format!("`+{name}` sets a boolean, and -{name} takes a value")));
                    }
                    parser.value_set(flag, Value::Boolean(true))?;
                }
                FlagForm::Minus => {
                    let value = parser.value_take(flag, &mut words)?;
                    parser.value_set(flag, value)?;
                }
            }
        } else if parser.is_for_build_program(word) {
            parser.build_arguments.push(word.clone());
        } else {
            parser.positionals.push(word.clone());
        }
    }
    parser.finish(environment, program_arguments).map(Parsed::Run)
}

/// How a flag stands on the line: `-name value`, `+name` or `-/name value` commented out.
#[derive(Clone, Copy)]
enum FlagForm {
    Minus,
    Plus,
    Commented,
}

struct FlagWritten<'word> {
    name: &'word str,
    form: FlagForm,
}

/// The flag a word writes, `None` for a word that is none, as is a lone `-`.
fn flag_written_form(word: &str) -> Option<FlagWritten<'_>> {
    if let Some(name) = word.strip_prefix("-/") {
        return Some(FlagWritten { name, form: FlagForm::Commented });
    }
    if let Some(name) = word.strip_prefix('+') {
        return Some(FlagWritten { name, form: FlagForm::Plus });
    }
    let name = word.strip_prefix('-').filter(|name| !name.is_empty())?;
    Some(FlagWritten { name, form: FlagForm::Minus })
}

struct Parser {
    command: &'static Command,
    values: Vec<(&'static str, Value)>,
    flag_phase: Option<&'static str>,
    positionals: Vec<String>,
    build_arguments: Vec<String>,
}

/// A usage error of `command`, its usage line after the message.
fn usage(command: &Command, message: String) -> Usage {
    Usage(format!("nya {}: {message}\nusage: {}", command.name, usage_line(command)))
}

impl Parser {
    fn usage(&self, message: String) -> Usage {
        usage(self.command, message)
    }

    /// Whether the build program gets a word that is no flag: every word but a path that stands first, since only the
    /// build program knows which of its flags take a value.
    fn is_for_build_program(&self, word: &str) -> bool {
        !self.command.words.is_empty()
            && (!self.positionals.is_empty() || !self.build_arguments.is_empty() || !is_path(word))
    }

    fn flags(&self) -> impl Iterator<Item = &'static Flag> + use<> {
        self.command.flags.iter().chain(COMMON_FLAGS)
    }

    fn flag_unknown(&self, name: &str) -> Usage {
        let names = self.flags().filter(|flag| !flag.hidden).map(|flag| flag.name);
        self.usage(format!("unknown flag `{name}`{}", suggestion(name, names)))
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
            let given_count = choice.names.iter().filter(|name| self.gives(name)).count();
            if given_count > 1 {
                let given: Vec<String> = choice
                    .names
                    .iter()
                    .filter(|name| self.gives(name))
                    .map(|name| member_written(self.command, name))
                    .collect();
                return Err(self.usage(format!("takes at most one of {}", given.join(" and "))));
            }
            if choice.required && given_count == 0 {
                let names: Vec<String> = choice.names.iter().map(|name| member_written(self.command, name)).collect();
                return Err(self.usage(format!("needs one of {}", names.join(" or "))));
            }
        }
        Ok(Invocation {
            command: self.command,
            positionals: self.positionals,
            values: self.values,
            flag_phase: self.flag_phase,
            build_arguments: self.build_arguments,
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
pub(crate) fn suggestion<'name>(word: &str, candidates: impl IntoIterator<Item = &'name str>) -> String {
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

/// Room for the usage line of most commands, so that writing it never grows the string.
const USAGE_LINE_BYTES: usize = 96;

/// `nya build [path] [debug|dev|release|profile] [-target <target>]`: the positionals, the default build program's
/// words and the shown flags of the command alone, the members of a choice joined by `|` where the first of them stands.
pub fn usage_line(command: &Command) -> String {
    let mut line = String::with_capacity(USAGE_LINE_BYTES);
    line.push_str("nya ");
    line.push_str(command.name);
    for positional in command.positionals {
        let dots = if positional.repeated { " ..." } else { "" };
        let item = UsageItem {
            name: positional.name,
            required: positional.required,
            written: positional.name.to_owned(),
            dots,
            is_positional: true,
        };
        usage_item_write(&mut line, command, &item);
    }
    words_write(&mut line, command);
    for flag in command.flags.iter().filter(|flag| !flag.hidden) {
        let item = UsageItem {
            name: flag.name,
            required: flag.required,
            written: flag_written(flag),
            dots: "",
            is_positional: false,
        };
        usage_item_write(&mut line, command, &item);
    }
    if command.program_arguments {
        line.push_str(" [-- arguments]");
    }
    line
}

/// One positional or flag of a usage line, as the line writes it.
struct UsageItem {
    name: &'static str,
    required: bool,
    written: String,
    dots: &'static str,
    is_positional: bool,
}

/// Writes one item: a choice once, at its first member, joined by `|`; else the item in brackets when optional.
fn usage_item_write(line: &mut String, command: &Command, item: &UsageItem) {
    let UsageItem { name, required, written, dots, is_positional } = item;
    let _ = match command.choices.iter().find(|choice| choice.names.contains(name)) {
        Some(choice) if choice.names[0] != *name => Ok(()),
        Some(choice) => {
            let members: Vec<String> = choice.names.iter().map(|name| member_written(command, name)).collect();
            let members = members.join(" | ");
            if choice.required { write!(line, " {members}") } else { write!(line, " [{members}]") }
        }
        None if !required => write!(line, " [{written}]{dots}"),
        None if *is_positional => write!(line, " <{written}>{dots}"),
        None => write!(line, " {written}"),
    };
}

/// Writes the words of the default build program as a usage line has them: the kinds of build as one choice, then each
/// other word.
fn words_write(line: &mut String, command: &Command) {
    let mut kinds = command.words.iter().filter(|word| word.is_kind).map(|word| word.name).peekable();
    if kinds.peek().is_some() {
        line.push_str(" [");
        for (index, name) in kinds.enumerate() {
            if index > 0 {
                line.push('|');
            }
            line.push_str(name);
        }
        line.push(']');
    }
    for word in command.words.iter().filter(|word| !word.is_kind) {
        let _ = write!(line, " [{}]", word.name);
    }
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

/// Every shown command's usage line and summary, the short help. The flags of every command are for tools and stand in
/// each command's own help.
pub fn help_general() -> String {
    let mut help = String::from("nya, the nya toolchain\n\ncommands:\n");
    for command in COMMANDS.iter().filter(|command| !command.hidden) {
        let _ = writeln!(help, "  {}\n      {}", usage_line(command), command.summary);
    }
    help.push_str("\n-help after a command prints its words and flags, those for tools among them\n");
    help
}

/// The command's usage line, summary, words and shown flags, its own and the common ones.
pub fn help_command(command: &Command) -> String {
    let mut help = format!("{}\n\n{}\n", usage_line(command), command.summary);
    if !command.words.is_empty() {
        help.push_str("\nwords of the default build program, a project's own build.nl may take others:\n");
        for word in command.words {
            let _ = writeln!(help, "  {:<32} {}", word.name, word.summary);
        }
    }
    if !command.flags.is_empty() {
        help.push_str("\nflags:\n");
        flags_write(&mut help, command.flags);
    }
    help.push_str("\nflags of every command, for tools:\n");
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
            let words = command.words.iter().map(|word| word.name);
            let names: Vec<&str> = positionals.chain(words).chain(flags).collect();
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
             usage: nya bench [path] [debug|dev|release|profile] [-only <symbol> | -match <text>]"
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
        let invocation = parsed("run main.nl dev -- release +x").expect("parses");
        assert_eq!(invocation.program_arguments, ["release", "+x"]);
        assert_eq!(invocation.kind_named(), Some("dev"));
        let invocation = parsed("check main.nl -compiler_seed 0x10 -compiler_threads 3").expect("parses");
        assert_eq!(invocation.number("compiler_seed"), Some(16));
        assert_eq!(invocation.number("compiler_threads"), Some(3));
    }

    /// What the default build program says to a line it refuses.
    fn refused(line: &str) -> String {
        let invocation =
            parsed(line).unwrap_or_else(|usage| panic!("nya {line} is no usage error of nya's: {}", usage.0));
        invocation.words_check().err().unwrap_or_else(|| panic!("nya {line} is refused")).0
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
        assert!(refused("check x.nl -formt json").contains("did you mean `format`"));
        assert!(parsed("check x -format json -format short").err().expect("twice").0.contains("twice"));
        assert!(parsed("version b").err().expect("extra").0.contains("`b`"));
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
        assert_eq!(parsed("check release").expect("parses").phase_needed(), None);
        assert_eq!(parsed("check release").expect("parses").word_phase_needed(), Some("P2"));
        assert_eq!(parsed("version +skill").expect("parses").phase_needed(), Some("P5"));
        assert_eq!(parsed("build").expect("parses").phase_needed(), None);
        for kind in KINDS {
            let line = format!("build x.nl {}", kind.name);
            assert_eq!(parsed(&line).expect("parses").word_phase_needed(), kind.phase, "{}", kind.name);
        }
        assert_eq!(parsed("build x.nl debug -target wasm64-web").expect("parses").phase_needed(), None);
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
        assert!(general.contains("nya check [path] [debug|dev|release|profile] [-target <target>]\n"), "{general}");
        assert!(general.contains("nya format [paths] ... [+check]\n"), "{general}");
        assert!(!general.contains("compiler_"), "the short help leaves tools' flags out");
        assert!(!general.contains("text|json"), "the short help leaves tools' flags out");
        assert!(general.contains("nya eval <expression> -in <file>"), "{general}");
        assert!(!general.contains("develop"), "a hidden command stays out of help");
        assert!(!general.contains("compiler_seed"), "a hidden flag stays out of help");
        let environment = SimulatedEnvironment::new(Vec::new(), Vec::new(), 1);
        let Ok(Parsed::Help(help)) = parse(&words("run -help"), &environment) else { panic!("help") };
        assert!(help.starts_with("nya run [path] [debug|dev|release|profile] [-target <target>]"), "{help}");
        assert!(help.contains("-format"), "a command's own help names the flags for tools");
    }

    #[test]
    fn edit_distance_counts_single_edits() {
        assert_eq!(edit_distance("check", "check"), 0);
        assert_eq!(edit_distance("chek", "check"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }
}
