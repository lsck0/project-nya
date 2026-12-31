//! `crates/nya/src/main.rs`, the `nya` executable: programs built and run through `$NYA_BIN`, COMPILER_SPEC, Source
//! layout.

use std::path::Path;

use fuzz::checkout::library_path;
use harness::sim::{Platform, ProcessCommand, ProcessOutput, files_remove};

const NYA_BIN: &str = "NYA_BIN";
const PROGRAM_DIRECTORY: &str = "target/cli/programs";
const WRITE_CALL: &str = "write(1, \"";

/// What `nya run -format json` gave for one program: the process's exit code, the program's standard output and the
/// exit code its summary names.
#[derive(PartialEq, Debug)]
struct ProgramRun {
    code: Option<i32>,
    stdout: String,
    summary_exit_code: Option<u64>,
}

/// Each `write(1, "<text>", <count>)` in `source` passes the byte count of its text, `\n` being one byte.
fn assert_write_counts(source: &str) {
    for (start, _) in source.match_indices(WRITE_CALL) {
        let rest = &source[start + WRITE_CALL.len()..];
        let (text, rest) = rest.split_once("\", ").expect("a write's text closes");
        let (count, _) = rest.split_once(')').expect("a write's count closes");
        let bytes = text.replace("\\n", "\n").len();
        assert_eq!(count.parse::<usize>().ok(), Some(bytes), "`{text}` is {bytes} bytes");
    }
}

/// The executable `$NYA_BIN` names.
fn nya_path(platform: &Platform) -> String {
    platform.environment.variable(NYA_BIN).expect("NYA_BIN is unset: `cargo xtask test cli` builds nya and sets it")
}

/// Writes `source` as `target/cli/programs/<name>/main.nl` and runs it with `$NYA_BIN run -format json`.
fn nya_run(name: &str, source: &str) -> ProcessOutput {
    nya_command_run("run", name, source)
}

/// Writes `source` as `target/cli/programs/<name>/main.nl` and gives it to `$NYA_BIN <command> -format json`.
fn nya_command_run(command: &str, name: &str, source: &str) -> ProcessOutput {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let path = Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let arguments = [command, &path.to_string_lossy(), "-format", "json"].map(str::to_owned).to_vec();
    platform
        .processes
        .run(&crate::process::core_limited(&ProcessCommand {
            program: nya.into(),
            arguments,
            directory: None,
            environment: Vec::new(),
        }))
        .expect("nya runs")
}

/// `nya_run`'s output as events.
fn program_run(name: &str, source: &str) -> ProgramRun {
    assert_write_counts(source);
    let output = nya_run(name, source);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    let stdout = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    let summary_exit_code =
        events.last().filter(|event| event["event"] == "summary").and_then(|event| event["exit_code"].as_u64());
    ProgramRun { code: output.code, stdout, summary_exit_code }
}

/// The integer scalars of P1a, R-030, the 128-bit ones waiting for R-199: name, signedness, bits.
const INTEGER_SCALARS: &[(&str, bool, u32)] = &[
    ("u8", false, 8),
    ("u16", false, 16),
    ("u32", false, 32),
    ("u64", false, 64),
    ("s8", true, 8),
    ("s16", true, 16),
    ("s32", true, 32),
    ("s64", true, 64),
];

/// R-031's widening between integers, the pairs `language/core`'s `T.(_)` covers, R-044: to a wider type of the same
/// signedness, or from unsigned to a strictly wider signed type, never from signed to unsigned.
fn integer_widens(from: (bool, u32), to: (bool, u32)) -> bool {
    let ((from_signed, from_bits), (to_signed, to_bits)) = (from, to);
    to_bits > from_bits && (from_signed == to_signed || !from_signed)
}

/// A program converting the extreme value of each integer scalar into every scalar it widens into, and its expected
/// output: a signed source's minimum keeps its sign, an unsigned source's maximum its bits. `T.(x)` initializes a `let`
/// with no type, whose address goes to a `*T` parameter, which no pointer to another type widens into, so only
/// `T.(_)` gives the value its type.
fn widening_program() -> (String, String) {
    let mut functions = String::new();
    let mut checks = String::new();
    let mut output = String::new();
    for &(to, to_signed, to_bits) in INTEGER_SCALARS {
        if !INTEGER_SCALARS.iter().any(|&(_, signed, bits)| integer_widens((signed, bits), (to_signed, to_bits))) {
            continue;
        }
        functions.push_str(&format!("const read_{to} := fn(pointer: *{to}) -> {to} {{\n    return pointer;\n}};\n\n"));
    }
    for &(from, from_signed, from_bits) in INTEGER_SCALARS {
        for &(to, to_signed, to_bits) in INTEGER_SCALARS {
            if !integer_widens((from_signed, from_bits), (to_signed, to_bits)) {
                continue;
            }
            functions.push_str(&format!(
                "const {to}_from_{from} := fn(value: {from}) -> {to} {{\n    let widened := {to}.(value);\n    return read_{to}(&widened);\n}};\n\n"
            ));
            let (argument, expected, shown) = if from_signed {
                let maximum = (1u64 << (from_bits - 1)) - 1;
                (
                    format!("(zero_{from} - {maximum}) - 1"),
                    format!("(zero_{to} - {maximum}) - 1"),
                    format!("-{}", maximum + 1),
                )
            } else {
                let maximum = u64::MAX >> (64 - from_bits);
                (maximum.to_string(), maximum.to_string(), maximum.to_string())
            };
            let line = format!("{from} {shown} to {to}\n");
            checks.push_str(&format!(
                "    switch {to}_from_{from}({argument}) == ({expected}) {{\n        case true: {{ write(1, \"{}\", {}); }};\n        case false: {{ write(1, \"wrong\\n\", 6); }};\n    }}\n",
                line.replace('\n', "\\n"),
                line.len()
            ));
            output.push_str(&line);
        }
    }
    let zeros: String = INTEGER_SCALARS
        .iter()
        .filter(|(_, signed, _)| *signed)
        .map(|(name, _, _)| format!("    let zero_{name}: {name} = 0;\n"))
        .collect();
    let source = format!(
        "scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\n{functions}const main := fn() {{\n{zeros}{checks}}};\n"
    );
    (source, output)
}

#[test]
fn r044_integer_conversion_widens_every_pair_at_run_time() {
    let (source, output) = widening_program();
    let run = program_run("r044_widening", &source);
    let expected = ProgramRun { code: Some(0), stdout: output, summary_exit_code: Some(0) };
    assert_eq!(run, expected, "sign and zero extension keep every value: {source}");
}

/// A union whose variants differ in payload size and one without a payload, each built from a run time index so no
/// tag is known while compiling, then switched with each payload bound.
const UNION_VARIANTS: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const READINGS_MAX: u64 = 4;

const Reading := union {
    small: u8;
    large: s64;
    idle;
};

const reading_for := fn(index: u64) -> Reading {
    return switch index {
        case 0: { .large(9000000000) };
        case 1: { .idle };
        case 2: { .small(200) };
        case _: { .idle };
    };
};

const report := fn(reading: Reading) {
    switch reading {
        case .small(value): {
            switch value == 200 {
                case true: { write(1, \"small 200\\n\", 10); };
                case false: { write(1, \"wrong\\n\", 6); };
            }
        };
        case .large(value): {
            switch value == 9000000000 {
                case true: { write(1, \"large 9000000000\\n\", 17); };
                case false: { write(1, \"wrong\\n\", 6); };
            }
        };
        case .idle: { write(1, \"idle\\n\", 5); };
    }
};

const main := fn() {
    let mut index: u64 = 0;
    loop limit iterations READINGS_MAX {
        switch index == READINGS_MAX {
            case true: { break; };
            case false: {};
        }
        report(reading_for(index));
        index = index + 1;
    }
};
";

#[test]
fn r211_switch_over_union_variants_runs_natively() {
    let run = program_run("r211_union_variants", UNION_VARIANTS);
    let stdout = "large 9000000000\nidle\nsmall 200\nidle\n".to_owned();
    let expected = ProgramRun { code: Some(0), stdout, summary_exit_code: Some(0) };
    assert_eq!(run, expected, "each variant's tag and payload survive the native build");
}

/// `Result`, `!` and `?` in one program: values wrapped into `.value` and `.some`, an error returned past a
/// `defer(.error)` and widened into the caller's list, `?` dropping it, and the success at the end of a `void` one.
const FAILURES: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const Failure := union { empty; too_long: u64; };

const checked_count := fn(count: u64) -> Result(u64, Failure) {
    if count == 0 {
        return .error(.empty);
    }
    if count > 9 {
        return .error(.too_long(count));
    }
    return count;
};

const narrow := fn(count: u64) -> Result(u64, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return count;
};

const wide := fn(count: u64) -> Result(u64, union { other; empty; }) {
    let mut log: u64 = 0;
    defer(.error) log_line(1);
    let found := narrow(count)! + 1;
    return found * 2;
};

const log_line := fn(which: u64) {
    write(1, \"deferred\\n\", 9);
};

const require := fn(count: u64) -> Result(void, Failure) {
    let checked := checked_count(count)!;
    write(1, \"required\\n\", 9);
};

const settle := fn(count: u64) -> Result(void, Failure) {
    defer(.error) write(1, \"undone\\n\", 7);
    defer(.success) write(1, \"kept\\n\", 5);
    let checked := checked_count(count)!;
};

const maybe := fn(count: u64) -> ?u64 {
    return wide(count)?;
};

const say := fn(good: b8) {
    if good { write(1, \"yes\\n\", 4); } else { write(1, \"no\\n\", 3); }
};

const same := fn(count: u64) -> Result(u16, union { big: u64; }) {
    if count > 60000 {
        return .error(.big(count));
    }
    return 7;
};

const widened := fn(count: u64) -> Result(u64, union { small; big: u64; }) {
    return same(count);
};

const main := fn() {
    switch wide(4) {
        case .value(value): { say(value == 10); };
        case .error(_): { say(false); };
    }
    switch wide(0) {
        case .value(_): { say(false); };
        case .error(failure): {
            switch failure {
                case .empty: { say(true); };
                case .other: { say(false); };
            }
        };
    }
    switch require(12) {
        case .value(_): { say(false); };
        case .error(failure): {
            switch failure {
                case .empty: { say(false); };
                case .too_long(count): { say(count == 12); };
            }
        };
    }
    switch require(3) {
        case .value(_): { say(true); };
        case .error(_): { say(false); };
    }
    switch maybe(0) {
        case .some(_): { say(false); };
        case .none: { say(true); };
    }
    let given: ?u64 = 7;
    switch given {
        case .some(value): { say(value == 7); };
        case .none: { say(false); };
    }
    switch widened(3) {
        case .value(value): { say(value == 7); };
        case .error(_): { say(false); };
    }
    switch widened(70000) {
        case .value(_): { say(false); };
        case .error(failure): {
            switch failure {
                case .small: { say(false); };
                case .big(count): { say(count == 70000); };
            }
        };
    }
    let failed := settle(0);
    let passed := settle(3);
};
";

#[test]
fn failures_return_early_and_widen_natively() {
    let run = program_run("failures", FAILURES);
    let stdout = "yes\ndeferred\nyes\nyes\nrequired\nyes\ndeferred\nyes\nyes\nyes\nyes\nundone\nkept\n".to_owned();
    let expected = ProgramRun { code: Some(0), stdout, summary_exit_code: Some(0) };
    assert_eq!(run, expected, "each failure reaches its caller, and each value its use");
}

/// Loops bounded by a parameter and by a call that nothing else makes, in functions that lose a side, R-197.
const BOUNDS_BESIDE_A_DEAD_SIDE: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const WIDE: b8 = true;

const rounds := fn() -> u64 {
    return 3;
};

const refused := fn() -> u64 {
    return 9;
};

const by_parameter := fn(count: u64) -> u64 {
    let mut done: u64 = 0;
    if WIDE { done = 1; } else { done = refused(); }
    loop limit iterations count {
        if done == count { break; }
        done = done + 1;
    }
    return done;
};

const by_call := fn() -> u64 {
    let mut done: u64 = 0;
    if WIDE { done = 1; }
    loop limit iterations rounds() {
        if done == 3 { break; }
        done = done + 1;
    }
    return done;
};

const main := fn() {
    if by_parameter(5) == 5 { write(1, \"parameter\\n\", 10); }
    if by_call() == 3 { write(1, \"call\\n\", 5); }
};
";

#[test]
fn a_loop_keeps_its_bound_where_a_side_never_runs() {
    let run = program_run("bounds_beside_a_dead_side", BOUNDS_BESIDE_A_DEAD_SIDE);
    let expected = ProgramRun { code: Some(0), stdout: "parameter\ncall\n".to_owned(), summary_exit_code: Some(0) };
    assert_eq!(run, expected, "each loop runs as often as its bound allows, R-067");
}

/// P1a's core in one program: `const`, `let` and `let mut`, functions and calls, a struct with field access, the
/// integer scalars and `b8`, `*T` and `*mut T`, `&` and `&mut`, `meta.element`, the labelled block, `switch` over `b8`,
/// integers and a union's variants with and without a payload, binding each payload, `loop` with `limit`, a labelled
/// block two nested loops leave by `break rows found;`, a bare `break` and `continue`, `return` and `@c_import` calls
/// into the C library.
const CORE: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import const calloc: fn(count: u64, size: u64) -> *mut Reading;
const meta := scope \"std/meta\";

const READING_BYTES_MAX: u64 = 64;
const ROWS_MAX: u64 = 8;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Sample := union {
    counted: s64;
    pointed: *mut Reading;
    missing;
};

const pairs_below := fn() -> u64 {
    let mut found: u64 = 0;
    let mut row: u64 = 0;
    let pairs: u64 = block:rows {
        loop limit iterations ROWS_MAX {
            row = row + 1;
            let mut column: u64 = 0;
            loop limit iterations ROWS_MAX {
                column = column + 1;
                switch row == 5 {
                    case true: { break rows found; };
                    case false: {};
                }
                switch column == row {
                    case true: { break; };
                    case false: {};
                }
                switch column == 2 {
                    case true: { continue; };
                    case false: {};
                }
                found = found + 1;
            }
        }
    };
    return pairs;
};

const describe := fn(sample: Sample) {
    switch sample {
        case .counted(count): {
            switch count == 25 {
                case true: { write(1, \"counted 25\\n\", 11); };
                case false: { write(1, \"wrong\\n\", 6); };
            }
        };
        case .pointed(pointer): {
            switch pointer.sensor == 7 {
                case true: { write(1, \"pointed 7\\n\", 10); };
                case false: { write(1, \"wrong\\n\", 6); };
            }
        };
        case .missing: { write(1, \"missing\\n\", 8); };
    }
};

const total := fn(readings: *mut Reading, count: u64) -> s64 {
    let mut sum: s64 = 0;
    let mut index: u64 = 0;
    loop limit iterations count {
        switch index == count {
            case true: { break; };
            case false: {};
        }
        sum = sum + meta.element(readings, index).value;
        index = index + 1;
    }
    return sum;
};

const first_over := fn(readings: *mut Reading, count: u64, threshold: s64) -> u64 {
    let mut index: u64 = 0;
    let found: u64 = block:search {
        loop limit iterations count {
            switch index == count {
                case true: { break; };
                case false: {};
            }
            switch meta.element(readings, index).value > threshold {
                case true: { break search index; };
                case false: {};
            }
            index = index + 1;
        }
        count
    };
    return found;
};

const add_into := fn(target: *mut s64, amount: s64) {
    *target = target + amount;
};

const read_through := fn(value: *s64) -> s64 {
    return value;
};

const main := fn() {
    const BASE: s64 = 5;
    let readings := calloc(4, READING_BYTES_MAX);
    meta.element(readings, 0).sensor = 7;
    meta.element(readings, 0).value = 10;
    meta.element(readings, 1).sensor = 8;
    meta.element(readings, 1).value = 20;
    meta.element(readings, 2).sensor = 9;
    meta.element(readings, 2).value = 30;
    switch total(readings, 3) == 60 {
        case true: { write(1, \"total 60\\n\", 9); };
        case false: { write(1, \"wrong\\n\", 6); };
    }
    switch first_over(readings, 3, 15) == 1 {
        case true: { write(1, \"first over 15 at 1\\n\", 19); };
        case false: { write(1, \"wrong\\n\", 6); };
    }
    switch first_over(readings, 3, 99) == 3 {
        case true: { write(1, \"none over 99\\n\", 13); };
        case false: { write(1, \"wrong\\n\", 6); };
    }
    let mut sum: s64 = BASE;
    add_into(&mut sum, 37);
    switch read_through(&sum) == 42 {
        case true: { write(1, \"pointer 42\\n\", 11); };
        case false: { write(1, \"wrong\\n\", 6); };
    }
    switch meta.element(readings, 2).sensor {
        case 9: { write(1, \"sensor 9\\n\", 9); };
        case _: { write(1, \"wrong\\n\", 6); };
    }
    switch pairs_below() == 4 {
        case true: { write(1, \"pairs 4\\n\", 8); };
        case false: { write(1, \"wrong\\n\", 6); };
    }
    let counted: Sample = .counted(25);
    let pointed: Sample = .pointed(readings);
    let missing: Sample = .missing;
    describe(missing);
    describe(counted);
    describe(pointed);
};
";

const CORE_OUTPUT: &str =
    "total 60\nfirst over 15 at 1\nnone over 99\npointer 42\nsensor 9\npairs 4\nmissing\ncounted 25\npointed 7\n";

/// The `nya` executable exits 3 and says so when standard output is full, and keeps its outcome when the reader closed
/// the pipe, R-337.
#[test]
fn a_full_standard_output_exits_3_and_a_closed_one_keeps_the_outcome() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let shell = |script: &str| {
        let arguments = ["-c", script, "sh", &nya].map(str::to_owned).to_vec();
        platform
            .processes
            .run(&crate::process::core_limited(&ProcessCommand {
                program: "bash".into(),
                arguments,
                directory: None,
                environment: Vec::new(),
            }))
            .expect("the shell runs")
    };
    let full = shell("\"$1\" version > /dev/full");
    let error = String::from_utf8_lossy(&full.stderr).into_owned();
    assert!(full.code == Some(3) && error.contains("the output was not written"), "{:?}: {error}", full.code);
    // `$!` is the reader, whose exit closes the pipe's last reading end before `nya` starts.
    let closed = shell("exec 3> >(exec true); wait $!; \"$1\" version >&3; echo $? >&2");
    assert_eq!(String::from_utf8_lossy(&closed.stderr), "0\n", "a closed pipe is no failure");
}

/// A pipe that an import or an embed names is an error at once, since its read may never end; the root file may be one,
/// as a shell's `<(...)` is.
#[test]
fn a_pipe_that_the_program_names_is_not_read() {
    let script = "mkdir -p \"$1/geo\" && cd \"$1\" && rm -f pipe.nl && mkfifo pipe.nl || exit 90\n\
                  printf 'scope main;\\nconst pipe := scope \"pipe\";\\nconst main := fn() { let q := pipe.K; };\\n' > main.nl\n\
                  printf 'scope main;\\nconst file := scope \"std/file\";\\nconst K := file.embed(\"pipe.nl\");\\n\
                  const main := fn() {};\\n' > embeds.nl\n\
                  for name in main embeds; do timeout 20 \"$0\" check $name.nl; echo \"code $?\" >&2; done\n\
                  timeout 20 sh -c 'echo \"scope main; const main := fn() {};\" > pipe.nl' & timeout 20 \"$0\" check pipe.nl; echo \"code $?\" >&2\n\
                  rm -f pipe.nl";
    let platform = Platform::real();
    let directory = Path::new(PROGRAM_DIRECTORY).join("pipe");
    let arguments = ["-c", script, &nya_path(&platform), &directory.to_string_lossy()].map(str::to_owned).to_vec();
    let command = ProcessCommand { program: "sh".into(), arguments, directory: None, environment: Vec::new() };
    let output = platform.processes.run(&crate::process::core_limited(&command)).expect("the shell runs");
    let told = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
    let codes: Vec<&str> = told.lines().filter(|line| line.starts_with("code ")).collect();
    assert_eq!(codes, ["code 1", "code 1", "code 0"], "{told}");
    assert_eq!(told.matches("error[N0002]").count(), 2, "{told}");
    assert_eq!(told.matches("it is neither a file nor a directory").count(), 2, "{told}");
}

/// `nya run` is transparent to the program's streams outside `json`, R-336: a prompt is there before the program ends,
/// its standard input is nya's, each stream keeps its bytes, and a reader that closes the pipe or an output that is full
/// ends a program that would write forever.
#[test]
fn a_running_program_reads_and_writes_the_streams_nya_was_given() {
    const INTERACTIVE: &str = "scope main;

@c_import const read: fn(descriptor: s32, bytes: *u8, count: u64) -> u64;
@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> u64;
@c_import const malloc: fn(size: u64) -> *u8;

const main := fn() {
    let prompt := write(1, \"name? \", 6);
    let line := malloc(64);
    let count := read(0, line, 64);
    let echoed := write(1, line, count);
    let told := write(2, \"told\\n\", 5);
};
";
    const ENDLESS: &str = "scope main;

@c_import const system: fn(command: *u8) -> s32;

const main := fn() {
    let status := system(\"yes\");
};
";
    const LARGE: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> u64;
@c_import const calloc: fn(count: u64, size: u64) -> *u8;

const main := fn() {
    let written := write(STREAM, calloc(1048576, 1), 1048576);
};
";
    const ABORTING: &str = "scope main;

@c_import const abort: fn() -> s32;

const main := fn() {
    let never := abort();
};
";
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let shell = |name: &str, source: &str, script: &str| {
        let path = Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl");
        platform.files.write(&path, source.as_bytes()).expect("the program writes");
        let arguments = ["-c", script, "sh", &nya, &path.to_string_lossy()].map(str::to_owned).to_vec();
        let output = platform
            .processes
            .run(&crate::process::core_limited(&ProcessCommand {
                program: "bash".into(),
                arguments,
                directory: None,
                environment: Vec::new(),
            }))
            .expect("the shell runs");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (output.code, text(&output.stdout), text(&output.stderr))
    };
    // The answer is sent only once the prompt has arrived, so a prompt held back until the end times out.
    let answered = shell(
        "interactive",
        INTERACTIVE,
        "coproc timeout 120 \"$1\" run \"$2\" -format human; exec 3<&${COPROC[0]} 4>&${COPROC[1]}
         read -r -N 6 -t 100 prompt <&3; [ \"$prompt\" = 'name? ' ] || exit 9
         echo Ada >&4; printf '%s' \"$prompt\"; cat <&3",
    );
    assert_eq!(answered, (Some(0), "name? Ada\n".to_owned(), "told\n".to_owned()));
    let closed =
        shell("endless", ENDLESS, "timeout 120 \"$1\" run \"$2\" -format human | head -n 1; exit ${PIPESTATUS[0]}");
    assert_eq!(closed, (Some(0), "y\n".to_owned(), String::new()), "the program ends with its reader");
    let (code, _, error) = shell("full", ENDLESS, "timeout 60 \"$1\" run \"$2\" -format human > /dev/full");
    assert!(
        code == Some(3) && error.contains("the output was not written"),
        "a full output ends it too: {code:?} {error}"
    );
    // The write is larger than a pipe holds, so the signal of the closed pipe ends the program inside it.
    let large = LARGE.replace("STREAM", "1");
    let (code, _, error) = shell("large", &large, "timeout 60 \"$1\" run \"$2\" -format human > /dev/full");
    assert!(code == Some(3) && error.contains("the output was not written"), "the disk's fault: {code:?} {error}");
    let large = LARGE.replace("STREAM", "2");
    let (code, output, _) = shell("large_error", &large, "timeout 60 \"$1\" run \"$2\" -format short 2> /dev/full");
    assert!(code == Some(3) && output.contains("error[N0028]"), "the disk's fault: {code:?} {output}");
    // Only `nya`'s own dump met the full output, so the signal is the program's own.
    let script = "timeout 60 \"$1\" run \"$2\" -compiler_dump tokens > /dev/full";
    let (code, ..) = shell("aborting", ABORTING, script);
    assert_eq!(code, Some(1), "a program that wrote nothing lost no output");
}

/// Where `nya` writes to a terminal the program does too, so colour, prompts and its size work, R-336; to a pipe it
/// writes through `nya`, and under `json` always. What `nya` says after the program begins a line of its own.
#[test]
fn a_program_sees_a_terminal_where_nya_has_one() {
    const ASKING: &str = "scope main;

@c_import const system: fn(command: *u8) -> s32;
@c_import const abort: fn() -> s32;

const main := fn() {
    let output := system(\"test -t 1 && printf 'output is one, ' || printf 'output is none, '\");
    let error := system(\"test -t 2 && printf 'error is one, ' || printf 'error is none, '\");
    let size := system(\"stty size <&2 | tr -d '\\n'\");
    let never := abort();
};
";
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let path = Path::new(PROGRAM_DIRECTORY).join("terminal").join("main.nl");
    platform.files.write(&path, ASKING.as_bytes()).expect("the program writes");
    // `script` gives its command a terminal and passes on what arrives there.
    let shell = |command: &str| {
        let script = format!("script=${{NYA_PRLIMIT%prlimit}}script; {command}");
        let arguments = ["-c", &script, "sh", &nya, &path.to_string_lossy()].map(str::to_owned).to_vec();
        let output = platform
            .processes
            .run(&crate::process::core_limited(&ProcessCommand {
                program: "bash".into(),
                arguments,
                directory: None,
                environment: Vec::new(),
            }))
            .expect("the shell runs");
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
    };
    let both = shell("\"$script\" -qec \"stty rows 31 cols 97; '$1' run '$2' -format short\" /dev/null < /dev/null");
    assert!(both.starts_with("output is one, error is one, 31 97\n"), "{both}");
    assert!(both.contains("error[N0027]"), "{both}");
    let error_alone = shell("\"$script\" -qec \"'$1' run '$2' -format short | cat\" /dev/null < /dev/null");
    assert!(error_alone.starts_with("output is none, error is one, "), "{error_alone}");
    let events = shell("\"$script\" -qec \"'$1' run '$2' -format json\" /dev/null < /dev/null");
    assert!(events.contains("output is none, "), "{events}");
    assert!(events.contains("error is none, "), "{events}");
}

/// An argument that is not UTF-8 is a usage error like any other: the summary is on standard output in the form the
/// other arguments ask for, R-336.
#[test]
fn an_argument_that_is_not_utf8_ends_in_one_summary() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    for (line, position, command) in [
        ("check $'\\xff' -format json", 2, serde_json::json!("check")),
        ("run ok.nl -format json -- $'a\\xffb'", 6, serde_json::json!("run")),
        ("$'\\xff' -format json", 1, serde_json::Value::Null),
    ] {
        let arguments = ["-c".to_owned(), format!("\"$1\" {line}"), "sh".to_owned(), nya.clone()].to_vec();
        let output = platform
            .processes
            .run(&crate::process::core_limited(&ProcessCommand {
                program: "bash".into(),
                arguments,
                directory: None,
                environment: Vec::new(),
            }))
            .expect("the shell runs");
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.code, Some(2), "nya {line}: {error}");
        assert!(error.starts_with(&format!("nya: argument {position} is not UTF-8: ")), "nya {line}: {error}");
        let summary: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON line");
        assert_eq!(summary["event"], "summary", "nya {line}");
        assert_eq!((&summary["command"], &summary["exit_code"]), (&command, &serde_json::json!(2)), "nya {line}");
    }
}

/// A signal that stops the compiler, as a fault in LLVM does, is an internal error: exit 4, the summary, and the report
/// with the replay line, Failure modes 9, R-337. The program under `nya run` sends it to its parent, `nya`, and sleeps on,
/// so the signal stops one thread of `nya` while its main thread is held inside the crash funnel, as by a stopped job.
#[test]
fn a_signal_in_the_compiler_exits_4_with_its_report() {
    let platform = Platform::real();
    for (name, number) in [("SIGSEGV", 11), ("SIGABRT", 6)] {
        let source = format!(
            "scope main;\n\n@c_import const getppid: fn() -> s32;\n\
             @c_import const kill: fn(process: s32, signal: s32) -> s32;\n\
             @c_import const sleep: fn(seconds: u32) -> u32;\n\n\
             const main := fn() {{\n    kill(getppid(), {number});\n    sleep(10);\n}};\n"
        );
        let output = nya_run(&format!("signal_{number}"), &source);
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.code, Some(4), "{name}: {error}");
        let summary: serde_json::Value = serde_json::from_slice(&output.stdout).expect("the summary alone");
        assert_eq!(summary["event"], "summary", "{name}");
        assert_eq!((&summary["command"], &summary["exit_code"]), (&"run".into(), &4.into()), "{name}");
        assert_eq!(summary["counts"], serde_json::json!({ "errors": 0, "warnings": 0 }), "{name}: the check's counts");
        let message = format!("the compiler was stopped by {name}");
        assert!(error.starts_with(&format!("nya run: internal error: {message}\n")), "{name}: {error}");
        assert!(error.contains("\nreplay: nya run "), "{name}: {error}");
        let report = error.lines().find_map(|line| line.strip_prefix("the crash report: ")).expect("a report's path");
        assert!(report.contains(&format!("{PROGRAM_DIRECTORY}/signal_{number}/out/crash/compiler/")), "{report}");
        let bytes = platform.files.read(Path::new(report)).expect("the report is written");
        let report: serde_json::Value = serde_json::from_slice(&bytes).expect("the report is JSON");
        assert_eq!(report["message"], message);
        assert!(report["events"].as_array().is_some_and(|events| !events.is_empty()), "the run's events: {report}");
        assert_eq!(report["stacks"][0]["probes"], serde_json::json!(["build", "run"]), "{report}");
    }
}

const LIMIT_STEP_BYTES: u64 = 16 << 20;
const LIMIT_STEPS: u64 = 20;

/// `nya` with `words`, stopped after a minute, where it may hold `address_bytes` of address space.
fn memory_limited(nya: &str, words: &[&str], address_bytes: u64) -> ProcessCommand {
    let script = "ulimit -S -v $(($1 / 1024)) && shift && exec timeout 60 \"$0\" \"$@\"";
    let limit = address_bytes.to_string();
    let arguments = ["-c", script, nya, &limit].into_iter().chain(words.iter().copied());
    crate::process::core_limited(&ProcessCommand {
        program: "bash".into(),
        arguments: arguments.map(str::to_owned).collect(),
        directory: None,
        environment: Vec::new(),
    })
}

/// A word `NYA_LLVM_ARENA` does not have is named and nothing runs, since a build that ignored it would look tested.
#[test]
fn a_misspelt_word_of_the_arena_ends_the_command() {
    let platform = Platform::real();
    let nya_run_with = |words: &str| {
        let command = ProcessCommand {
            program: nya_path(&platform).into(),
            arguments: vec!["version".to_owned()],
            directory: None,
            environment: vec![("NYA_LLVM_ARENA".to_owned(), words.to_owned())],
        };
        platform.processes.run(&crate::process::core_limited(&command)).expect("nya runs")
    };
    assert_eq!(nya_run_with("protect, stats").code, Some(0));
    let output = nya_run_with("stats protct");
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(2), "{error}");
    assert_eq!(error, "nya: NYA_LLVM_ARENA has no word `protct`: it takes off, protect, forget and stats\n");
    assert!(output.stdout.is_empty());
}

/// The least address space that `nya` starts in, where the dynamic loader finds room for its libraries.
fn address_bytes_least(platform: &Platform, nya: &str) -> u64 {
    let starts = |address_bytes: &u64| {
        let output = platform.processes.run(&memory_limited(nya, &["version"], *address_bytes));
        output.expect("the shell runs").code == Some(0)
    };
    (1..100).map(|step| step * LIMIT_STEP_BYTES).find(starts).expect("the libraries of nya fit 1.6 GB")
}

/// A check reserves nothing for LLVM and goes on with the threads the machine starts, and a build under a limit gets
/// as many slices of LLVM's arena as fit: none of them ends or says a word.
#[test]
fn a_command_takes_what_a_limit_leaves_of_threads_and_of_the_arena() {
    const ROOM_BYTES: u64 = 3 << 30;
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let directory = Path::new(PROGRAM_DIRECTORY).join("memory_shared");
    files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
    let path = directory.join("main.nl");
    platform.files.write(&path, b"scope main;\n\nconst main := fn() {\n};\n").expect("the program writes");
    let trace = directory.join("trace.json");
    let address_bytes = address_bytes_least(&platform, &nya) + ROOM_BYTES;
    for (command, threads) in [("check", "64"), ("build", "2")] {
        let source = path.to_string_lossy();
        let trace_path = trace.to_string_lossy();
        let words = [command, &source, "-compiler_threads", threads, "-compiler_trace", &trace_path];
        let output = platform.processes.run(&memory_limited(&nya, &words, address_bytes)).expect("the shell runs");
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.code, Some(0), "nya {command}: {error}");
        assert!(!error.contains("arena"), "nya {command}: {error}");
        let events = platform.files.read(&trace).expect("the trace is written");
        let events = String::from_utf8(events).expect("the trace is UTF-8");
        assert_eq!(events.contains("executor.threads_refused"), command == "check", "nya {command}");
        assert_eq!(events.contains("arena.slices"), command == "build", "nya {command}");
    }
}

/// A source file whose room the machine refuses is no unreadable file: the command ends in exit 4 and names its bytes.
#[test]
fn a_refused_read_of_a_source_ends_in_an_internal_error_that_names_its_bytes() {
    const COMMENT_BYTES: usize = 40 << 20;
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let directory = Path::new(PROGRAM_DIRECTORY).join("memory_read_refused");
    files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
    let path = directory.join("main.nl");
    let source = format!("scope main;\n\n// {}\nconst main := fn() {{\n}};\n", "x".repeat(COMMENT_BYTES));
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let named = format!("internal error: no memory for {} bytes", source.len());
    let least = address_bytes_least(&platform, &nya);
    for command in ["check", "build"] {
        let words = [command, &path.to_string_lossy(), "-compiler_threads", "1"];
        let limited = memory_limited(&nya, &words, least + LIMIT_STEP_BYTES);
        let output = platform.processes.run(&limited).expect("nya runs under a limit");
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.code, Some(4), "nya {command}: {error}");
        assert!(error.contains(&named), "nya {command}: {error}");
    }
    files_remove(platform.files.as_ref(), &directory).expect("the project is removed");
}

/// A source that is a pipe tells no length, so what it is refused is named by the call that stayed refused.
#[test]
fn a_refused_read_of_a_pipe_names_the_bytes_it_asked_for() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let directory = Path::new(PROGRAM_DIRECTORY).join("memory_pipe_refused");
    files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
    let path = directory.join("main.nl");
    platform.files.write(&directory.join("build.nl"), b"scope build;\n").expect("the project writes");
    let script = "mkfifo \"$1\" && { timeout 60 head -c 80000000 /dev/zero > \"$1\" & } && ulimit -S -v $(($2 / 1024)) \
                  && exec timeout 60 \"$0\" check \"$1\" -compiler_threads 1";
    let limit = (address_bytes_least(&platform, &nya) + LIMIT_STEP_BYTES).to_string();
    let arguments = ["-c", script, &nya, &path.to_string_lossy(), &limit].map(str::to_owned).to_vec();
    let checked = ProcessCommand { program: "bash".into(), arguments, directory: None, environment: Vec::new() };
    let output = platform.processes.run(&crate::process::core_limited(&checked)).expect("nya runs under a limit");
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(4), "{error}");
    assert!(error.contains("internal error: no memory for "), "{error}");
    files_remove(platform.files.as_ref(), &directory).expect("the project is removed");
}

/// Under any limit on its address space `nya` answers or ends as Failure modes 9 says, exit 4 with the bytes it asked
/// for and a report, or exit 3 where its threads cannot start: never by a signal, and never in silence. The limits
/// begin where the dynamic loader finds room for the libraries.
#[test]
fn memory_the_machine_refuses_ends_in_an_exit_code_that_says_so() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let directory = Path::new(PROGRAM_DIRECTORY).join("memory_refused");
    files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
    let functions: String = (0..4_000)
        .map(|index| format!("const value_{index} := fn(left: u64) -> u64 {{\n    return left + {index};\n}};\n\n"))
        .collect();
    let path = directory.join("main.nl");
    let source = format!("scope main;\n\n{functions}const main := fn() {{\n}};\n");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let limited_run = |words: &[&str], address_bytes: u64| {
        platform.processes.run(&memory_limited(&nya, words, address_bytes)).expect("nya runs under a limit")
    };
    let least = address_bytes_least(&platform, &nya);
    let mut refusals_named = 0;
    for (command, threads) in [("check", "1"), ("check", "3"), ("build", "1")] {
        for step in 1..=LIMIT_STEPS {
            let address_bytes = least + step * LIMIT_STEP_BYTES;
            let output = limited_run(&[command, &path.to_string_lossy(), "-compiler_threads", threads], address_bytes);
            let error = String::from_utf8_lossy(&output.stderr);
            let run =
                format!("nya {command} on {threads} threads in {address_bytes} bytes: {:?}: {error}", output.code);
            assert!(matches!(output.code, Some(0 | 1 | 3 | 4)), "{run}");
            assert!(output.code != Some(4) || error.contains("no memory for "), "{run}");
            refusals_named += u32::from(output.code == Some(4) && error.contains("no memory for "));
        }
    }
    assert!(refusals_named > 0, "no limit refused the compiler's own work");
}

#[test]
fn r267_core_program_compiles_to_a_native_executable() {
    let run = program_run("r267_core", CORE);
    let expected = ProgramRun { code: Some(0), stdout: CORE_OUTPUT.to_owned(), summary_exit_code: Some(0) };
    assert_eq!(run, expected, "the core alone builds and runs natively");
}

/// A panic in a worker thread's job reaches standard error as `nya`'s own report alone: the default hook, which would
/// print `thread 'nya-worker-0' panicked at`, sees none of it.
#[test]
fn a_workers_panic_prints_the_internal_error_alone() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let directory = Path::new(PROGRAM_DIRECTORY).join("worker_panic");
    files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
    let path = directory.join("main.nl");
    platform.files.write(&path, b"scope main;\n").expect("the program writes");
    let source = path.to_string_lossy();
    let arguments =
        ["check", &source, "-compiler_fault", "load.read", "-compiler_threads", "4"].map(str::to_owned).to_vec();
    let output = platform
        .processes
        .run(&crate::process::core_limited(&ProcessCommand {
            program: nya.into(),
            arguments,
            directory: None,
            environment: Vec::new(),
        }))
        .expect("nya runs");
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(4), "{error}");
    assert!(error.contains("nya check: internal error: fault injected at probe load.read"), "{error}");
    assert!(!error.contains("panicked at"), "{error}");
}

/// `nya format -` whose standard output is a device that is always full exits 3 and says why.
#[cfg(target_os = "linux")]
#[test]
fn format_of_standard_input_to_a_full_device_fails() {
    let platform = Platform::real();
    let nya = nya_path(&platform);
    let command = ProcessCommand {
        program: "sh".into(),
        arguments: ["-c", "printf 'scope main;\n' | \"$0\" format - > /dev/full", &nya].map(str::to_owned).into(),
        directory: None,
        environment: Vec::new(),
    };
    let output = platform.processes.run(&crate::process::core_limited(&command)).expect("the shell starts");
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(3), "{error}");
    assert!(error.contains("nya: the output was not written: "), "{error}");
}

/// A file that only its owner reads stays so while `nya format` replaces it. The limit on file sizes ends the process
/// in the middle of the new text, so the copy beside the file shows the rights it was written under.
#[test]
fn a_replaced_file_never_has_its_text_in_a_copy_others_may_read() {
    let platform = crate::process::platform_limited();
    let directory = Path::new(PROGRAM_DIRECTORY).join("owner_only");
    if platform.files.exists(&directory) {
        files_remove(platform.files.as_ref(), &directory).expect("an earlier run's files are removed");
    }
    let path = directory.join("main.nl");
    let line = "const held_value_of_a_long_name:u64=1;\n";
    let source = format!("scope main;\n\n{}", line.repeat(1000));
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let shell = |script: &str, words: &[&str]| {
        let arguments = [&["-c", script], words].concat().into_iter().map(str::to_owned).collect();
        let command = ProcessCommand { program: "sh".into(), arguments, directory: None, environment: Vec::new() };
        platform.processes.run(&command).expect("the shell starts")
    };
    let path = path.to_str().expect("the path is UTF-8");
    let limited = "umask 022; chmod 600 \"$1\"; ulimit -f 1; exec \"$0\" format \"$1\"";
    let formatted = shell(limited, &[&nya_path(&platform), path]);
    assert_eq!(formatted.code, None, "the limit ends nya: {}", String::from_utf8_lossy(&formatted.stderr));

    let entries = platform.files.read_dir(&directory).expect("the directory reads");
    let copy = entries.iter().find(|entry| entry.extension().is_some_and(|extension| extension == "replace"));
    let copy = copy.and_then(|copy| copy.to_str()).unwrap_or_else(|| panic!("a copy is left: {entries:?}"));
    let rights = shell("stat -c %a \"$0\"", &[copy]).stdout;
    assert_eq!(String::from_utf8_lossy(&rights).trim_end(), "600", "the rights of {copy}");
}

/// A form of a later phase is refused with its phase, whichever of the program's files the threads check first.
#[test]
fn a_form_of_a_later_phase_is_refused_with_its_phase() {
    let output = nya_command_run("check", "later_phase", "scope main;\n\nconst Kind := union u8 { first; };\n");
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    let path = error.split_once("` at ").map_or("", |(_, place)| place.trim_end());
    assert!(path.ends_with("main.nl:3:15"), "{error}");
    let expected = format!("nya check: not supported yet: P6, `union u8 {{ first; }}` at {path}\n");
    assert_eq!((output.code, error.as_str()), (Some(2), expected.as_str()));
}

/// A form of a later phase ends the check with its phase wherever the program reaches it: in what a plain function of
/// `std/` names, a generic one, a constant of its body, the clause of a generic struct, a value of the body, and the
/// same behind a generic function of the program and in the layout of an instance. No query that a form stopped is asked
/// again by the lowering.
#[test]
fn a_form_of_a_later_phase_is_refused_wherever_the_program_reaches_it() {
    const KIND: &str = "const Kind := union u8 { first; };\n";
    const CALLS_STD: &str =
        "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.waits(\"hello\");\n};\n";
    let in_std = [
        ("plain", "P6", format!("{KIND}pub const waits := fn(text: String) {{\n    let kind: Kind = .first;\n}};\n")),
        ("generic", "P6", format!("{KIND}pub const waits := fn(value: $T) {{\n    let kind: Kind = .first;\n}};\n")),
        ("constant", "P6", format!("pub const waits := fn(value: $T) {{\n{KIND}    let kind: Kind = .first;\n}};\n")),
        (
            "clause",
            "P7",
            "const meta := scope \"std/meta\";\nconst Held := struct(T: type) { value: T; } \
             requires meta.require(1 < 2, \"held\", 3);\npub const waits := fn(value: $T) {\n    \
             let held := Held(T).{ value = value };\n};\n"
                .to_owned(),
        ),
        ("value", "P3", "pub const waits := fn(value: $T) {\n    let half: f16 = 0.5;\n};\n".to_owned()),
    ];
    let in_program = [
        ("own_constant", "P6", format!("const hold := fn(value: $T) {{\n{KIND}    let kind: Kind = .first;\n}};\n")),
        (
            "layout",
            "P6",
            "const Pair := struct(T: type) { first: T; second: T; };\nconst hold := fn(value: $T) {\n    \
             let pair: Pair(T) = .{ first = value, second = value };\n};\n"
                .to_owned(),
        ),
    ];
    for (name, phase, added) in in_std {
        assert_later_phase(name, phase, &added, CALLS_STD);
    }
    for (name, phase, declared) in in_program {
        let calls = "const go := fn(flag: b1) { hold(flag); };\n\nconst main := fn() { };\n";
        assert_later_phase(name, phase, "", &format!("scope main;\n\n{declared}\n{calls}"));
    }
}

/// A clause that names no parameter is evaluated, R-084: one that holds lets the program build and run.
#[test]
fn a_clause_without_a_parameter_that_holds_builds_and_runs() {
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\n\
                  const Held := struct(T: type) { value: T; } requires 1 < 2;\n\
                  const hold := fn(value: $T) requires 1 < 2 {\n    let held := Held(T).{ value = value };\n    \
                  io.println(held.value);\n};\n\n\
                  const main := fn() {\n    hold(\"held\");\n};\n";
    let run = program_run("clause_without_a_parameter", source);
    assert_eq!((run.code, run.stdout.as_str(), run.summary_exit_code), (Some(0), "held\n", Some(0)));
}

/// Asserts that `nya check` of `source`, over a `std/` whose `io` ends with `added`, says that `phase` brings a form.
fn assert_later_phase(name: &str, phase: &str, added: &str, source: &str) {
    let platform = Platform::real();
    let directory = Path::new(PROGRAM_DIRECTORY).join(format!("later_phase_{name}"));
    for file in ["core.nl", "io.nl", "meta.nl"] {
        let text = platform.files.read(&Path::new("lib").join(library_path(file))).expect("std/ reads");
        let added = if file == "io.nl" { added } else { "" };
        let text = [text.as_slice(), b"\n", added.as_bytes()].concat();
        platform.files.write(&directory.join("lib").join(library_path(file)), &text).expect("std/ writes");
    }
    let path = directory.join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let library = std::path::absolute(directory.join("lib")).expect("the directory has a path");
    let command = ProcessCommand {
        program: nya_path(&platform).into(),
        arguments: ["check".to_owned(), path.to_string_lossy().into_owned()].to_vec(),
        directory: None,
        environment: vec![("NYA_LIB".to_owned(), library.to_string_lossy().into_owned())],
    };
    let output = platform.processes.run(&command).expect("nya runs");
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    let refused = format!("nya check: not supported yet: {phase}, `");
    assert_eq!(output.code, Some(2), "{name}: {error}");
    assert!(error.starts_with(&refused), "{name}: {error}");
    let place = error.split_once("` at ").and_then(|(_, place)| place.split_once(".nl:"));
    assert!(place.is_some(), "{name}: {error}");
}

/// Pointers that may be absent, `?*T`, in one program: to and from C, in fields and results, through pointers, and
/// left early with `?`.
const ABSENT_POINTERS: &str = "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import const strchr: fn(text: *u8, character: s32) -> ?*u8;
@c_import const calloc: fn(count: u64, size: u64) -> ?*mut u64;
@c_import const free: fn(memory: ?*mut u64);

const Node := struct {
    value: u32;
    next: ?*Node = .none;
};

const say := fn(good: b8) {
    if good { write(1, \"yes\\n\", 4); } else { write(1, \"no\\n\", 3); }
};

const value_or_zero := fn(target: ?*u32) -> u32 {
    return switch target {
        case .some(pointer): { *pointer };
        case .none: { 0 };
    };
};

const next_of := fn(node: *Node) -> ?*Node {
    return node.next;
};

const second_value := fn(node: *Node) -> ?u32 {
    let next := next_of(node)?;
    return next.value;
};

const is_absent := fn(target: *?*Node) -> b8 {
    return switch *target {
        case .none: { true };
        case .some(_): { false };
    };
};

const increment := fn(target: ?*mut u32) {
    switch target {
        case .some(pointer): { *pointer = *pointer + 1; };
        case .none: {};
    }
};

const main := fn() {
    switch strchr(\"abc\", 98) {
        case .some(character): { say(*character == 98); };
        case .none: { say(false); };
    }
    switch strchr(\"abc\", 122) {
        case .none: { say(true); };
        case .some(_): { say(false); };
    }
    let memory := calloc(1, 8);
    switch memory {
        case .some(number): { *number = 7; say(*number == 7); };
        case .none: { say(false); };
    }
    free(memory);
    free(.none);

    let last: Node = .{ value = 3 };
    let first: Node = .{ value = 2, next = &last };
    say(is_absent(&last.next));
    say(not is_absent(&first.next));
    switch second_value(&first) {
        case .some(value): { say(value == 3); };
        case .none: { say(false); };
    }
    switch second_value(&last) {
        case .some(_): { say(false); };
        case .none: { say(true); };
    }

    let mut count: u32 = 4;
    increment(&mut count);
    increment(.none);
    say(value_or_zero(&count) == 5);
    say(value_or_zero(.none) == 0);
};
";

#[test]
fn a_pointer_that_may_be_absent_is_null_in_c_and_none_here() {
    let run = program_run("absent_pointers", ABSENT_POINTERS);
    let expected = ProgramRun { code: Some(0), stdout: "yes\n".repeat(9), summary_exit_code: Some(0) };
    assert_eq!(run, expected, "a null address is `.none` on both sides");
}

/// A `?*T` where something else holds it: the zero of one, an array's element, another optional's payload, a name a
/// guard or an `if let` binds, and a place that C sets to null.
const HELD_ABSENT_POINTERS: &str = "scope main;

const meta := scope \"std/meta\";

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import const calloc: fn(count: u64, size: u64) -> ?*mut u8;
@c_import const strsep: fn(rest: *mut ?*mut u8, delimiters: *u8) -> ?*mut u8;

const say := fn(good: b8) {
    if good { write(1, \"yes\\n\", 4); } else { write(1, \"no\\n\", 3); }
};

const is_absent := fn(target: ?*u32) -> b8 {
    return switch target {
        case .none: { true };
        case .some(_): { false };
    };
};

const depth := fn(target: ??*u32) -> u32 {
    return switch target {
        case .none: { 0 };
        case .some(inner): {
            switch inner {
                case .none: { 1 };
                case .some(pointer): { *pointer };
            }
        };
    };
};

const is_nine := fn(target: ?*u32) -> b8 {
    return switch target {
        case .some(pointer) if *pointer == 9: { true };
        case .some(_): { false };
        case .none: { false };
    };
};

const value_or_zero := fn(target: ?*u32) -> u32 {
    if let .some(pointer) := target {
        return *pointer;
    }
    return 0;
};

const main := fn() {
    let nine: u32 = 9;
    let eight: u32 = 8;
    let present: ?*u32 = &nine;
    let absent: ?*u32 = .none;

    say(is_absent(meta.zero(?*u32)));

    let pointers: (?*u32)[3] = .{ present, absent, present };
    say(is_absent(pointers[1]));
    say(not is_absent(pointers[2]));

    say(depth(.none) == 0);
    say(depth(.some(absent)) == 1);
    say(depth(.some(present)) == 9);

    say(is_nine(present));
    say(not is_nine(&eight));
    say(not is_nine(absent));

    say(value_or_zero(present) == 9);
    say(value_or_zero(absent) == 0);

    let mut rest := calloc(1, 8);
    let whole := strsep(&mut rest, \",\");
    say(switch whole { case .some(_): { true }; case .none: { false }; });
    say(switch rest { case .some(_): { false }; case .none: { true }; });
};
";

#[test]
fn an_absent_pointer_held_by_another_value_stays_the_null_address() {
    let run = program_run("held_absent_pointers", HELD_ABSENT_POINTERS);
    let expected = ProgramRun { code: Some(0), stdout: "yes\n".repeat(13), summary_exit_code: Some(0) };
    assert_eq!(run, expected, "every holder keeps `.none` as the null address");
}

/// Two shaders of a triangle, the module of the first a constant and the second's a value of `main`, which writes both
/// after it has read the magic number and the count of each at run time.
const TRIANGLE: &str = "scope main;

const gpu := scope \"std/gpu\";
const math := scope \"std/math\";

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import const exit: fn(code: s32);

const Varying := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

@shader(.vertex)
const corner := fn(@gpu.vertex_index vertex: u32) -> Varying {
    if vertex == 0 {
        return .{ position = .{ 0, 0.5, 0, 1 }, color = .{ 1, 0, 0 } };
    }
    if vertex == 1 {
        return .{ position = .{ 0.5, -0.5, 0, 1 }, color = .{ 0, 1, 0 } };
    }
    return .{ position = .{ -0.5, -0.5, 0, 1 }, color = .{ 0, 0, 1 } };
};

@shader(.fragment)
const shade := fn(input: Varying) -> @gpu.target(0) f32x4 {
    return .{ input.color, 1 };
};

const CORNER_SPIRV := gpu.spirv(corner);

const module_write := fn(module: Slice(*u8)) {
    let is_spirv := module[0] == 0x03 and module[1] == 0x02 and module[2] == 0x23 and module[3] == 0x07;
    if not is_spirv or module.count % 4 != 0 {
        exit(9);
    }
    let written := write(1, module.start, module.count);
};

const main := fn() {
    module_write(CORNER_SPIRV);
    module_write(gpu.spirv(shade));
};
";

/// The SPIR-V modules that a build of `source` in `mode` writes when it runs.
fn modules_written(source: &str, mode: &str) -> Vec<Vec<u8>> {
    let platform = Platform::real();
    let current = platform.environment.current_directory().expect("the working directory reads");
    let project = current.join(PROGRAM_DIRECTORY).join(format!("triangle_{mode}"));
    platform.files.write(&project.join("main.nl"), source.as_bytes()).expect("the program writes");
    let main = project.join("main.nl").to_string_lossy().into_owned();
    let run = |program: String, arguments: &[&str]| {
        let arguments = arguments.iter().map(|argument| (*argument).to_owned()).collect();
        let command = ProcessCommand { program: program.into(), arguments, directory: None, environment: Vec::new() };
        let output = platform.processes.run(&crate::process::core_limited(&command)).expect("the program starts");
        assert_eq!(output.code, Some(0), "{mode}: {}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    run(nya_path(&platform), &["build", &main, mode]);
    let written = run(project.join("out/bin/main").to_string_lossy().into_owned(), &[]);
    // No instruction of the two shaders holds the magic number.
    let starts: Vec<usize> = (0..written.len()).step_by(4).filter(|&at| written[at..].starts_with(&MAGIC)).collect();
    let ends = starts.iter().skip(1).copied().chain([written.len()]);
    let modules: Vec<Vec<u8>> = starts.iter().zip(ends).map(|(&start, end)| written[start..end].to_vec()).collect();
    for (index, module) in modules.iter().enumerate() {
        let path = project.join(format!("{index}.spv"));
        platform.files.write(&path, module).expect("the module writes");
        run("spirv-val".to_owned(), &["--target-env", "vulkan1.0", &path.to_string_lossy()]);
    }
    modules
}

/// The bytes of SPIR-V's magic number, 0x07230203, in the order R-093 gives.
const MAGIC: [u8; 4] = [0x03, 0x02, 0x23, 0x07];

#[test]
fn a_program_holds_the_spirv_of_its_shaders() {
    let debug = modules_written(TRIANGLE, "debug");
    let release = modules_written(TRIANGLE, "release");
    assert_eq!((debug.len(), release.len()), (2, 2), "a module for each entry");
    // The same place, so an old constant would be found.
    let edited = modules_written(&TRIANGLE.replace("0, 0.5, 0, 1", "0, 0.75, 0, 1"), "release");
    assert_ne!(edited[0], release[0], "the edited entry gives another module");
    assert_eq!(edited[1], release[1], "and the other entry the same");
}
