//! The commands of `cargo xtask` in one table, `COMMANDS`, from which their dispatch, their help and their usage come.
//!
//! 1. `command_line_run` answers `help` with `help_text`, finds the command and refuses a flag its row does not name.
//! 2. The command's `run` does the work.
//! 3. A command that cannot read its arguments says `command_usage`.

use std::process::ExitCode;

use crate::traceability::line_print;
use crate::{
    Failures, archives, arguments_end, bench, change, ci, commits, documents, fuzz_smoke, hash, hook, lines, parent,
    same, scaling, structure, style, traceability,
};

/// `forms` is what may follow the name, one line of usage each.
struct XtaskCommand {
    name: &'static str,
    forms: &'static [&'static str],
    summary: &'static str,
    flags: &'static [CommandFlag],
    run: fn(&[String]) -> Result<ExitCode, Failures>,
}

struct CommandFlag {
    name: &'static str,
    summary: &'static str,
}

const HELP_NAMES: &[&str] = &["help", "-help", "--help", "-h"];
const PARENT_FLAG: CommandFlag = CommandFlag {
    name: "--parent",
    summary: "the commit the change is judged against, found where it is not named, or none for a first commit",
};
const MODE_FLAG: CommandFlag = CommandFlag { name: "--mode", summary: "the mode of the gate whose tests it judges" };
const FAILING_FLAG: CommandFlag =
    CommandFlag { name: "--failing", summary: "the listed tests that failed in it on the development build" };
const FAILING_RELEASE_FLAG: CommandFlag =
    CommandFlag { name: "--failing-release", summary: "the listed tests that failed in it in release" };

const COMMANDS: &[XtaskCommand] = &[
    XtaskCommand {
        name: "archives",
        forms: &["[--check|--save|--pins] [<archive>...]"],
        summary: "build the shipped C archives that are not there yet, every one or those named",
        flags: &[
            CommandFlag { name: "--check", summary: "build each twice and compare the bytes" },
            CommandFlag { name: "--save", summary: "write their hashes instead of comparing them" },
            CommandFlag { name: "--pins", summary: "check the sources against their pins and compile nothing" },
        ],
        run: |arguments| succeeded(archives::archives_run(arguments)),
    },
    XtaskCommand {
        name: "bench",
        forms: &["[--check] [--budgets <path>]"],
        summary: "measure every row of benches/budgets.toml",
        flags: &[
            CommandFlag {
                name: "--check",
                summary: "fail a row over its budget, and lower a budget far above its count",
            },
            CommandFlag { name: "--budgets", summary: "compare with this file, which is never written" },
        ],
        run: |arguments| succeeded(bench::bench_run(arguments)),
    },
    XtaskCommand {
        name: "budgets",
        forms: &["[--parent <sha|none>]"],
        summary: "fail a budget the change loosens without a dated decision",
        flags: &[PARENT_FLAG],
        run: |arguments| succeeded(change::budgets_run(arguments)),
    },
    XtaskCommand {
        name: "checks",
        forms: &[""],
        summary: "run what the gate runs before it builds",
        flags: &[],
        run: ci::checks_only_run,
    },
    XtaskCommand {
        name: "ci",
        forms: &["fast", "full"],
        summary: "run the gate: fast before every landing on master, full at a finished feature",
        flags: &[],
        run: ci::ci_run,
    },
    XtaskCommand {
        name: "commands",
        forms: &[""],
        summary: "print the name of every command, one a line",
        flags: &[],
        run: |arguments| succeeded(commands_run(arguments)),
    },
    XtaskCommand {
        name: "commits",
        forms: &["[--message <file>]"],
        summary: "fail an unlanded commit whose message breaks the commit form",
        flags: &[CommandFlag {
            name: "--message",
            summary: "judge the message in the file, as git's commit-msg hook does",
        }],
        run: |arguments| succeeded(commits::commits_run(arguments)),
    },
    XtaskCommand {
        name: "documents",
        forms: &["[--parent <sha|none>]"],
        summary: "hold the documents to their width, their characters and their limits",
        flags: &[PARENT_FLAG],
        run: |arguments| succeeded(documents::documents_run(arguments)),
    },
    XtaskCommand {
        name: "fuzz",
        forms: &["<target> [<input>]"],
        summary: "fuzz one target until it finds an input, or run it over the one input",
        flags: &[],
        run: fuzz_smoke::fuzz_run,
    },
    XtaskCommand {
        name: "fuzz-smoke",
        forms: &[""],
        summary: "fuzz every target at once for half a minute, an hour at a phase's gate",
        flags: &[],
        run: |arguments| succeeded(fuzz_smoke::fuzz_smoke_run(arguments)),
    },
    XtaskCommand {
        name: "gitleaks",
        forms: &[""],
        summary: "fail a secret in an unlanded commit or in the edits",
        flags: &[],
        run: |arguments| succeeded(hook::gitleaks_run(arguments)),
    },
    XtaskCommand {
        name: "hash",
        forms: &["", "--check [--parent <sha|none>]", "--write"],
        summary: "print the hash of each listed gate test",
        flags: &[
            CommandFlag { name: "--check", summary: "compare them with the frozen ones and with the parent's" },
            CommandFlag { name: "--write", summary: "freeze them in tests/requirements.toml" },
            PARENT_FLAG,
        ],
        run: |arguments| succeeded(hash::hash_run(arguments)),
    },
    XtaskCommand {
        name: "hook",
        forms: &["pre-commit"],
        summary: "judge the staged files as git's pre-commit hook: formatting, spelling and secrets",
        flags: &[],
        run: hook::hook_run,
    },
    XtaskCommand {
        name: "lines",
        forms: &["[--parent <sha|none>]"],
        summary: "count each component's lines against its budget",
        flags: &[PARENT_FLAG],
        run: |arguments| succeeded(lines::lines_run(arguments)),
    },
    XtaskCommand {
        name: "parent",
        forms: &[
            "--mode <fast|full> [--failing <id>...] [--failing-release <id>...] [--parent <sha|none>]",
            "--tier full [--parent <sha|none>]",
        ],
        summary: "run the failed and the added tests on the parent, for a regression or a test that proves nothing",
        flags: &[
            MODE_FLAG,
            FAILING_FLAG,
            FAILING_RELEASE_FLAG,
            CommandFlag { name: "--tier", summary: "run the full tier on the change itself, for a landing on ci fast" },
            PARENT_FLAG,
        ],
        run: parent::parent_run,
    },
    XtaskCommand {
        name: "same",
        forms: &["[--quick] [--parent <sha|none>]"],
        summary: "compare what the parent's nya and the change's give over one corpus, for a refactor that changes no byte",
        flags: &[
            CommandFlag { name: "--quick", summary: "a part of the corpus, and every dump on 8 threads" },
            PARENT_FLAG,
        ],
        run: same::same_run,
    },
    XtaskCommand {
        name: "scaling",
        forms: &[""],
        summary: "write the calls to the allocator that fell into benches/budgets.toml",
        flags: &[],
        run: |arguments| succeeded(scaling::scaling_run(arguments)),
    },
    XtaskCommand {
        name: "structure",
        forms: &[""],
        summary: "hold every file to the layout and the sources to the rules of their crate",
        flags: &[],
        run: |arguments| succeeded(structure::structure_run(arguments)),
    },
    XtaskCommand {
        name: "style",
        forms: &["[--write] [--parent <sha|none>]"],
        summary: "hold the sources to the rules of code style, by file no more often broken than in benches/style.toml",
        flags: &[CommandFlag { name: "--write", summary: "write today's counts into the table instead" }, PARENT_FLAG],
        run: |arguments| succeeded(style::style_run(arguments)),
    },
    XtaskCommand {
        name: "test",
        forms: &["[<target>...]"],
        summary: "build nya and run the tests of the targets, printing the failures that are not open",
        flags: &[],
        run: ci::test_run,
    },
    XtaskCommand {
        name: "trace",
        forms: &["--mode <fast|full> [--failing <id>...] [--failing-release <id>...]"],
        summary: "trace each requirement to its tests, and each tick to their passing",
        flags: &[MODE_FLAG, FAILING_FLAG, FAILING_RELEASE_FLAG],
        run: |arguments| succeeded(traceability::trace_run(arguments)),
    },
    XtaskCommand {
        name: "typos",
        forms: &[""],
        summary: "fail a misspelled word that .typos.toml does not allow",
        flags: &[],
        run: |arguments| succeeded(hook::typos_run(arguments)),
    },
];

// ----------------------------------------------------------------------------------------------------------- dispatch

/// Runs what follows `cargo xtask`.
pub fn command_line_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    let Some((name, rest)) = arguments.split_first() else {
        return Err(Failures::one("xtask", "arguments", "names no command: `cargo xtask help` lists them"));
    };
    if is_help(name) {
        let text = match rest.first() {
            Some(command) => command_help_text(command_find(command)?),
            None => help_text(),
        };
        line_print(text.trim_end());
        return Ok(ExitCode::SUCCESS);
    }
    let command = command_find(name)?;
    if rest.iter().any(|argument| is_help(argument)) {
        line_print(command_help_text(command).trim_end());
        return Ok(ExitCode::SUCCESS);
    }
    flags_check(command, rest)?;
    (command.run)(rest)
}

fn is_help(argument: &str) -> bool {
    HELP_NAMES.contains(&argument)
}

fn command_find(name: &str) -> Result<&'static XtaskCommand, Failures> {
    let command = COMMANDS.iter().find(|command| command.name == name);
    command.ok_or_else(|| Failures::one("xtask", name, "is no command: `cargo xtask help` lists them"))
}

/// Refuses a flag the row does not name, so that none works unlisted.
fn flags_check(command: &XtaskCommand, arguments: &[String]) -> Result<(), Failures> {
    let is_known = |argument: &String| command.flags.iter().any(|flag| flag.name == argument);
    let unknown = arguments.iter().find(|argument| argument.starts_with("--") && !is_known(argument));
    let Some(argument) = unknown else { return Ok(()) };
    let message = format!("unknown argument {argument}, {}", command_usage(command.name));
    Err(Failures::one("xtask", command.name, message))
}

fn succeeded(result: Result<(), Failures>) -> Result<ExitCode, Failures> {
    result.map(|()| ExitCode::SUCCESS)
}

/// `commands` prints the name of every command, one a line.
fn commands_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end("commands", arguments)?;
    COMMANDS.iter().for_each(|command| line_print(command.name));
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------- help

/// `usage: cargo xtask <name> <form>`, every form of it.
pub fn command_usage(name: &str) -> String {
    let mut lines = Vec::new();
    for command in COMMANDS.iter().filter(|command| command.name == name) {
        lines.extend(command.forms.iter().map(|form| format!("cargo xtask {name} {form}").trim_end().to_owned()));
    }
    format!("usage: {}", lines.join(" | "))
}

fn help_text() -> String {
    let mut text = "usage: cargo xtask <command> [<arguments>]\n\n".to_owned();
    for command in COMMANDS {
        text.push_str(&format!("  {:<12} {}\n", command.name, command.summary));
    }
    text.push_str("\ncargo xtask help <command> shows its flags\n");
    text
}

fn command_help_text(command: &XtaskCommand) -> String {
    let mut text = format!("cargo xtask {}: {}\n{}\n", command.name, command.summary, command_usage(command.name));
    for flag in command.flags {
        text.push_str(&format!("  {:<12} {}\n", flag.name, flag.summary));
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn each_command_names_the_same_flags_in_its_forms_and_its_help() {
        for command in COMMANDS {
            let forms = command.forms.join(" ");
            let words = forms.split([' ', '[', ']', '|']).filter(|word| word.starts_with("--"));
            let shown: BTreeSet<&str> = words.collect();
            let explained: BTreeSet<&str> = command.flags.iter().map(|flag| flag.name).collect();
            assert_eq!(shown, explained, "{}", command.name);
            assert!(!command.summary.is_empty(), "{}", command.name);
            assert!(!command.summary.ends_with('.'), "{}", command.name);
        }
        assert!(COMMANDS.is_sorted_by_key(|command| command.name));
    }

    #[test]
    fn command_line_run_refuses_a_flag_the_table_does_not_name() {
        let run = |words: &[&str]| {
            let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            command_line_run(&words).err().unwrap_or_default().lines
        };
        let refused = "ci: FAIL xtask lines unknown argument --quick, usage: cargo xtask lines [--parent <sha|none>]";
        assert_eq!(run(&["lines", "--quick"]), [refused]);
        assert_eq!(run(&["absent"]), ["ci: FAIL xtask absent is no command: `cargo xtask help` lists them"]);
        assert_eq!(run(&["help", "absent"]).len(), 1);
        for words in [["commands"].as_slice(), &["help"], &["lines", "--help"]] {
            assert_eq!(run(words), Vec::<String>::new(), "{words:?}");
        }
    }

    #[test]
    fn the_help_shows_every_command_and_each_flag() {
        let help = help_text();
        for command in COMMANDS {
            assert!(help.contains(command.name), "{help}");
            assert!(help.contains(command.summary), "{help}");
            let own = command_help_text(command);
            assert!(command.flags.iter().all(|flag| own.contains(flag.summary)), "{own}");
        }
        assert_eq!(command_usage("ci"), "usage: cargo xtask ci fast | cargo xtask ci full");
    }
}
