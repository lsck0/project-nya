//! `crates/backend/src/trap_report.rs`: each trap's record and the one handler an output holds, read from objects of
//! every level and by running programs whose modules trap.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Object, Optimization, REPORT_OBJECT, module_generate, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolKind, Symbols, Type};
use backend::lower::module_sites_place;
use harness::jobs::ThreadExecutor;
use harness::sim::{Platform, ProcessCommand};

use super::{BUILD_DIRECTORY, PROGRAM_DIRECTORY, executable_build, executable_run, source_run};

/// The names of the trap handlers the file at `path` defines.
fn trap_handlers(platform: &Platform, path: &Path) -> Vec<String> {
    let command = ProcessCommand {
        program: "llvm-nm".into(),
        arguments: vec!["--defined-only".to_owned(), "--format=just-symbols".to_owned(), path.display().to_string()],
        directory: None,
        environment: Vec::new(),
    };
    let listed = platform.processes.run(&command).expect("llvm-nm of the pinned LLVM runs");
    let symbols = String::from_utf8(listed.stdout).expect("symbols are UTF-8");
    symbols.lines().filter(|symbol| symbol.starts_with("__nya_trap_report")).map(str::to_owned).collect()
}

/// R-121: a trap in either of a program's two modules names its own file, line and column through the one handler the
/// executable holds.
#[test]
fn a_trap_in_each_of_two_modules_names_its_own_file() {
    let shapes = "scope shapes;\n\npub const next := fn(value: u8) -> u8 {\n    return value + 1;\n};\n";
    let program = |call: &str| {
        format!(
            "scope main;\n\nconst shapes := scope \"shapes\";\n\n\
             const double := fn(value: u8) -> u8 {{\n    return value * 2;\n}};\n\n\
             const main := fn() {{\n    let doubled := double(1);\n    let value := {call}(255);\n}};\n"
        )
    };
    for (name, call, file, site) in [
        ("trap_modules_root", "double", "main.nl", "6:18"),
        ("trap_modules_imported", "shapes.next", "shapes.nl", "4:18"),
    ] {
        let platform = Platform::real();
        let directory = Path::new(PROGRAM_DIRECTORY).join(name);
        platform.files.write(&directory.join("shapes.nl"), shapes.as_bytes()).expect("the import writes");
        let run = source_run(name, program(call).as_bytes());
        assert_eq!((run.code, run.stdout.as_str()), (101, ""), "{}", run.stderr);
        assert_eq!(run.stderr, format!("trap: overflow at {}:{site}\n", directory.join(file).display()));
        assert_eq!(trap_handlers(&platform, &directory.join("out/bin/main")).len(), 1, "one handler per program");
    }
}

/// The module `name` of one function `<name>.halve(value: u32, by: u32) -> u32`, dividing, its site at `line`; with
/// `callee`, also an entry that calls it to halve 6 by 0.
fn halving_module(name: &str, line: u32, callee: Option<&str>) -> Module {
    let word = Type::class(Class::U32);
    let mut symbols = Symbols::default();
    let halve = symbols.add(SymbolKind::Function, format!("{name}.halve").as_bytes());
    let mut builder = FunctionBuilder::new(halve, &[word, word], word);
    builder.site_set(0);
    let (value, by) = (builder.parameter(0), builder.parameter(1));
    let halved = builder.binary(Opcode::Divide, word, value, by);
    builder.return_value(Some(halved));
    let mut functions = vec![builder.finish()];
    if let Some(callee) = callee {
        let main = symbols.add(SymbolKind::Function, format!("{name}.main").as_bytes());
        let callee = symbols.add(SymbolKind::Function, callee.as_bytes());
        let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
        let (six, zero) = (builder.integer(Class::U32, 6), builder.integer(Class::U32, 0));
        builder.call(callee, word, &[six, zero]);
        builder.return_value(None);
        functions.push(builder.finish());
    }
    let entry = callee.map(|_| 1);
    let mut module = Module { name: name.to_owned(), symbols, functions, entry };
    module_sites_place(&mut module, &format!("{name}.nl"), |_, _| (line, 1));
    module
}

/// R-121: an output without an entry holds the handler once, in an object of its own that is the same whatever the
/// modules are, so an edit of one module leaves every other object as it was.
#[test]
fn an_output_without_an_entry_holds_one_handler_no_edit_generates_again() {
    let generate = |modules: Vec<Module>| {
        let modules = modules.into_iter().map(Arc::new).collect();
        let results = modules_generate(&ThreadExecutor::new(2), modules, &CodegenOptions::host());
        results.into_iter().map(|result| result.expect("the modules generate")).collect::<Vec<_>>()
    };
    let objects = generate(vec![halving_module("left", 1, None), halving_module("right", 1, None)]);
    let names: Vec<&str> = objects.iter().map(|object| object.name.as_str()).collect();
    assert_eq!(names, ["left", "right", REPORT_OBJECT]);
    let platform = Platform::real();
    let held = objects.iter().map(|object| {
        let path = Path::new(BUILD_DIRECTORY).join("trap_library").join(format!("{}.o", object.name));
        platform.files.write(&path, &object.bytes).expect("the object writes");
        trap_handlers(&platform, &path).len()
    });
    assert_eq!(held.collect::<Vec<_>>(), [0, 0, 1]);
    let edited = generate(vec![halving_module("left", 2, None), halving_module("right", 1, None)]);
    let same: Vec<bool> = objects.iter().zip(&edited).map(|(before, after)| before == after).collect();
    assert_eq!(same, [false, true, true], "the edited module's object alone changes");
    let alone = generate(vec![halving_module("right", 1, None)]);
    assert_eq!(alone[..], objects[1..], "no other module is in an object's bytes");
}

/// R-121: two nya outputs that each hold the handler link into one program, and a trap in either names its own site,
/// also once LLVM's passes ran, which read none of the assembly that names the sites.
#[test]
fn two_outputs_that_each_hold_the_handler_link_into_one_program() {
    let platform = Platform::real();
    let outputs = [("own", "first.halve", "first.nl:3:1"), ("other", "second.halve", "second.nl:4:1")];
    for (level, options) in [("debug", CodegenOptions::host()), ("release", CodegenOptions::release())] {
        let object = |module| module_generate(&Arc::new(module), &options).expect("the module generates");
        for (name, callee, path) in outputs {
            let objects = [object(halving_module("first", 3, Some(callee))), object(halving_module("second", 4, None))];
            let executable = executable_build(&platform, &format!("trap_outputs_{name}_{level}"), &objects);
            assert_eq!(trap_handlers(&platform, &executable).len(), 1, "{level}: the linker keeps one of two");
            let run = executable_run(&executable, None);
            assert_eq!(
                (run.code, String::from_utf8_lossy(&run.stderr).into_owned()),
                (Some(101), format!("trap: division at {path}\n")),
                "{level}"
            );
        }
    }
}

/// The one record of `halving_module("one", 1, ..)` after its address: the line's length, the line and the padding.
const RECORD_LINE: &[u8] = b"\x1d\0\0\0trap: division at one.nl:1:1\n\0\0\0\0\0\0\0";
const RECORD_BYTES: usize = 8 + RECORD_LINE.len();

/// What an object holds of its trap records.
#[derive(PartialEq, Eq, Debug)]
struct ObjectRecords {
    /// How often `RECORD_LINE` stands in the object.
    lines: usize,
    /// Each relocation of the records' section: its place, its kind and the symbol it leads to.
    relocations: Vec<String>,
}

/// The records of the object `halving_module` gives for `triple` at `optimization`, with an entry that calls the
/// module's one trapping function.
fn object_records(triple: &str, optimization: Optimization) -> ObjectRecords {
    let platform = Platform::real();
    let mut options = CodegenOptions { optimization, ..CodegenOptions::host() };
    options.target.triple = triple.to_owned();
    let module = Arc::new(halving_module("one", 1, Some("one.halve")));
    let results = modules_generate(&ThreadExecutor::new(1), vec![module], &options);
    let object = results.into_iter().next().expect("the module has an object").expect("the module generates");
    let path = Path::new(BUILD_DIRECTORY).join("trap_records").join(format!("{triple}_{optimization:?}.o"));
    platform.files.write(&path, &object.bytes).expect("the object writes");
    let command = ProcessCommand {
        program: "llvm-readobj".into(),
        arguments: vec!["-r".to_owned(), path.display().to_string()],
        directory: None,
        environment: Vec::new(),
    };
    let listed = platform.processes.run(&command).expect("llvm-readobj of the pinned LLVM runs");
    let listed = String::from_utf8(listed.stdout).expect("the relocations are UTF-8");
    // `Section (5) .relanya_traps {`, then one line a relocation, `0x0 R_X86_64_64 .text 0x1E`, then `}`.
    let is_records = |line: &&str| line.ends_with("nya_traps {") || line.ends_with(".nyatr$m {");
    let lines = listed.lines().skip_while(|line| !is_records(line)).skip(1).take_while(|line| line.trim() != "}");
    ObjectRecords {
        lines: object.bytes.windows(RECORD_LINE.len()).filter(|bytes| *bytes == RECORD_LINE).count(),
        relocations: lines.map(|line| line.split_whitespace().take(3).collect::<Vec<_>>().join(" ")).collect(),
    }
}

/// R-121: a trap's record has one format at every level, whether data names the trap's block, `-O0`, or assembly in the
/// block writes it, `-O1` and `-O2`, which brings a record with each copy of the trap that inlining makes.
#[test]
fn trap_records_have_one_format_at_every_level() {
    for (triple, address) in [
        ("x86_64-unknown-linux-gnu", "R_X86_64_64"),
        ("aarch64-unknown-linux-gnu", "R_AARCH64_ABS64"),
        ("x86_64-w64-windows-gnu", "IMAGE_REL_AMD64_ADDR64"),
        ("aarch64-w64-windows-gnu", "IMAGE_REL_ARM64_ADDR64"),
    ] {
        let records = |count: usize| ObjectRecords {
            lines: count,
            relocations: (0..count).map(|index| format!("0x{:X} {address} .text", index * RECORD_BYTES)).collect(),
        };
        assert_eq!(object_records(triple, Optimization::None), records(1), "{triple}");
        for optimization in [Optimization::Less, Optimization::Default] {
            let copied = object_records(triple, optimization);
            let places = "the function's, its copy's in the entry and that one's in C's `main`";
            assert_eq!(copied, records(3), "{triple} at {optimization:?}: {places}");
        }
    }
}

/// A C program that calls the nya function `one.halve`, whose first parameter is the context, and that has or meets
/// other handlers of `SIGILL`. Its argument says which: `earlier_*` installs one before any function of `.init_array`
/// without a priority runs, nya's among them, and `later_*` in `main`.
const SIGNALS_SOURCE: &str = r#"
#define _GNU_SOURCE
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <ucontext.h>
#include <unistd.h>

#if defined(__x86_64__)
#define ILLEGAL "ud2"
#define ILLEGAL_STEP(context) ((context)->uc_mcontext.gregs[REG_RIP] += 2)
#elif defined(__aarch64__)
#define ILLEGAL "udf #0"
#define ILLEGAL_STEP(context) ((context)->uc_mcontext.pc += 4)
#endif

unsigned one_halve(void *context, unsigned value, unsigned by) __asm__("one.halve");

static void say(const char *text) { (void)!write(1, text, strlen(text)); }

static void end_on_signal(int signal, siginfo_t *information, void *context) {
    int is_fault = information->si_code > 0 && information->si_addr && context;
    say(signal != SIGILL ? "another signal" : is_fault ? "fault" : "sent");
    _exit(7);
}

static void return_on_signal(int signal) { say(signal == SIGILL ? "seen " : "another signal "); }

static void step_over_on_signal(int signal, siginfo_t *information, void *context) {
    say("stepped ");
    ILLEGAL_STEP((ucontext_t *)context);
}

static void mask_on_signal(int signal) {
    sigset_t mask;
    sigprocmask(SIG_BLOCK, 0, &mask);
    say(sigismember(&mask, SIGUSR1) ? "masked " : "unmasked ");
    say(sigismember(&mask, SIGILL) ? "deferred " : "undeferred ");
}

static void information_handler_install(void (*handler)(int, siginfo_t *, void *)) {
    struct sigaction action = {.sa_sigaction = handler, .sa_flags = SA_SIGINFO};
    sigaction(SIGILL, &action, 0);
}

static void plain_handler_install(void (*handler)(int), int flags, int masked) {
    struct sigaction action = {.sa_handler = handler, .sa_flags = flags};
    if (masked) sigaddset(&action.sa_mask, masked);
    sigaction(SIGILL, &action, 0);
}

__attribute__((constructor(101))) static void before(int count, char **arguments) {
    const char *name = count > 1 ? arguments[1] : "";
    if (strncmp(name, "earlier_information", 19) == 0) information_handler_install(end_on_signal);
    if (strncmp(name, "earlier_step", 12) == 0) information_handler_install(step_over_on_signal);
    if (strncmp(name, "earlier_once", 12) == 0) plain_handler_install(return_on_signal, SA_RESETHAND, 0);
    if (strncmp(name, "earlier_mask", 12) == 0) plain_handler_install(mask_on_signal, 0, SIGUSR1);
    if (strncmp(name, "earlier_undeferred", 18) == 0) plain_handler_install(mask_on_signal, SA_NODEFER, 0);
    if (strncmp(name, "earlier_plain", 13) == 0) signal(SIGILL, return_on_signal);
    if (strncmp(name, "earlier_ignore", 14) == 0) signal(SIGILL, SIG_IGN);
}

int main(int count, char **arguments) {
    const char *name = count > 1 ? arguments[1] : "";
    if (strncmp(name, "later", 5) == 0) information_handler_install(end_on_signal);
    if (strstr(name, "_sent")) raise(SIGILL);
    if (strstr(name, "_foreign")) __asm__ volatile(ILLEGAL);
    say("on");
    return (int)one_halve(0, 6, 0);
}
"#;

/// The object clang makes of the C program `source`.
fn c_object(platform: &Platform, name: &str, source: &str) -> Object {
    let directory = Path::new(BUILD_DIRECTORY).join(name);
    let (source_path, object_path) = (directory.join("main.c"), directory.join("main.o"));
    platform.files.write(&source_path, source.as_bytes()).expect("the source writes");
    let paths = [&source_path, &object_path].map(|path| path.display().to_string());
    let words = ["-c", "-O1", "-Wall", "-Werror", "-o", &paths[1], &paths[0]].map(str::to_owned).to_vec();
    let command = ProcessCommand {
        program: PathBuf::from(fuzz::differential::CLANG),
        arguments: words,
        directory: None,
        environment: Vec::new(),
    };
    let compiled = platform.processes.run(&command).expect("clang runs");
    assert_eq!(compiled.code, Some(0), "{}", String::from_utf8_lossy(&compiled.stderr));
    let bytes = platform.files.read(&object_path).expect("clang wrote the object");
    let model = module_generate(&Arc::new(halving_module(name, 1, None)), &CodegenOptions::host());
    Object { name: name.to_owned(), bytes, ..model.expect("the module generates") }
}

/// R-121: nya's handler reports its own traps alone. An illegal instruction of C's, or a `SIGILL` a process sent, does
/// what it did without nya: it ends the program by that signal, or enters the handler that stood there before nya's,
/// with the same arguments, flags and mask. nya's stays installed whatever that handler does, and one installed after
/// nya's takes nya's traps too.
#[test]
fn a_sigill_that_is_no_trap_of_nyas_goes_where_it_went_before() {
    const TRAP: &str = "trap: division at one.nl:1:1\n";
    let platform = Platform::real();
    for (level, options) in [("debug", CodegenOptions::host()), ("release", CodegenOptions::release())] {
        let halving = module_generate(&Arc::new(halving_module("one", 1, None)), &options);
        let program = c_object(&platform, &format!("trap_signals_{level}_main"), SIGNALS_SOURCE);
        let objects = [halving.expect("the module generates"), program];
        let executable = executable_build(&platform, &format!("trap_signals_{level}"), &objects);
        // Its argument, its status, `None` when a signal ended it, and what it wrote to each stream.
        for (argument, code, stdout, stderr) in [
            ("none", Some(101), "on", TRAP),
            ("none_foreign", None, "", ""),
            ("none_sent", None, "", ""),
            ("earlier_information", Some(101), "on", TRAP),
            ("earlier_information_foreign", Some(7), "fault", ""),
            ("earlier_information_sent", Some(7), "sent", ""),
            ("earlier_plain", Some(101), "on", TRAP),
            ("earlier_plain_sent", Some(101), "seen on", TRAP),
            ("earlier_step_foreign", Some(101), "stepped on", TRAP),
            // Entered once: the instruction it returned to ends the program, and a second signal does.
            ("earlier_once_foreign", None, "seen ", ""),
            ("earlier_once_sent", Some(101), "seen on", TRAP),
            ("earlier_mask_sent", Some(101), "masked deferred on", TRAP),
            ("earlier_undeferred_sent", Some(101), "unmasked undeferred on", TRAP),
            ("earlier_ignore", Some(101), "on", TRAP),
            ("earlier_ignore_sent", Some(101), "on", TRAP),
            ("earlier_ignore_foreign", None, "", ""),
            ("later", Some(7), "onfault", ""),
        ] {
            let command = ProcessCommand {
                program: executable.clone(),
                arguments: vec![argument.to_owned()],
                directory: None,
                environment: Vec::new(),
            };
            let run = platform.processes.run(&crate::process::core_limited(&command)).expect("the program runs");
            let (written, reported) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
            assert_eq!((run.code, &*written, &*reported), (code, stdout, stderr), "{level}: {argument}");
        }
    }
}

/// A C program that leaves `kept` in `stdout`'s buffer and has `one.halve` trap while its argument's threads or
/// descriptors stand in the way of the report.
const OBSTACLES_SOURCE: &str = r#"
#define _GNU_SOURCE
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>
#include <unistd.h>

unsigned one_halve(void *context, unsigned value, unsigned by) __asm__("one.halve");

static pthread_barrier_t started;

static void *standard_input_read(void *unused) {
    pthread_barrier_wait(&started);
    getchar();
    return unused;
}

static void *standard_output_hold(void *unused) {
    flockfile(stdout);
    pthread_barrier_wait(&started);
    for (;;) pause();
    return unused;
}

static void *trap(void *unused) {
    pthread_barrier_wait(&started);
    one_halve(0, 6, 0);
    return unused;
}

static void on_alarm(int signal) {}

static void *alarm_wait(void *unused) {
    sigset_t alarms;
    int signal;
    sigemptyset(&alarms);
    sigaddset(&alarms, SIGALRM);
    for (;;) sigwait(&alarms, &signal);
    return unused;
}

/// Does with `SIGALRM` what `name` says, for this thread and those it starts later.
static void alarm_use(const char *name) {
    int is_waited = strstr(name, "alarm_waited") != 0;
    if (strstr(name, "alarm_ignored")) signal(SIGALRM, SIG_IGN);
    if (strstr(name, "alarm_handled")) {
        struct itimerval often = {{0, 1000}, {0, 1000}};
        signal(SIGALRM, on_alarm);
        setitimer(ITIMER_REAL, &often, 0);
    }
    if (is_waited || strstr(name, "alarm_blocked")) {
        sigset_t alarms;
        sigemptyset(&alarms);
        sigaddset(&alarms, SIGALRM);
        pthread_sigmask(SIG_BLOCK, &alarms, 0);
    }
    if (is_waited) {
        pthread_t thread;
        pthread_create(&thread, 0, alarm_wait, 0);
        usleep(50000);
    }
    if (strstr(name, "alarm_blocked")) raise(SIGALRM);
}

/// Makes `descriptor` a pipe nobody writes to or reads from, full where `is_full`.
static void pipe_put(int descriptor, int is_full) {
    int ends[2];
    char byte = 0;
    if (pipe(ends)) _exit(1);
    if (is_full) {
        fcntl(ends[1], F_SETFL, O_NONBLOCK);
        while (write(ends[1], &byte, 1) == 1) {}
        fcntl(ends[1], F_SETFL, 0);
    }
    dup2(ends[is_full], descriptor);
}

int main(int count, char **arguments) {
    const char *name = count > 1 ? arguments[1] : "";
    void *(*beside)(void *) = 0;
    setvbuf(stdout, 0, _IOFBF, 4096);
    fputs("kept", stdout);
    alarm_use(name);
    if (strcmp(name, "input_read") == 0) {
        pipe_put(0, 0);
        beside = standard_input_read;
    }
    if (strncmp(name, "output_held", 11) == 0) beside = standard_output_hold;
    if (strcmp(name, "output_full") == 0) pipe_put(1, 1);
    if (strcmp(name, "error_full") == 0) pipe_put(2, 1);
    if (strcmp(name, "second_thread") == 0 || strcmp(name, "both_threads") == 0) beside = trap;
    if (beside) {
        pthread_t thread;
        pthread_barrier_init(&started, 0, 2);
        pthread_create(&thread, 0, beside, 0);
        pthread_barrier_wait(&started);
        if (beside == standard_input_read) usleep(50000);
        if (strcmp(name, "second_thread") == 0) pthread_join(thread, 0);
    }
    return (int)one_halve(0, 6, 0);
}
"#;

/// R-121: a trap ends the process with 101 whatever its other threads do and whether anything reads its outputs, and
/// says so in one line. Only an output that a time limit gives up is missing.
#[test]
fn a_trap_ends_the_process_whatever_its_threads_and_outputs_wait_for() {
    const TRAP: &str = "trap: division at one.nl:1:1\n";
    let platform = Platform::real();
    for (level, options) in [("debug", CodegenOptions::host()), ("release", CodegenOptions::release())] {
        let halving = module_generate(&Arc::new(halving_module("one", 1, None)), &options);
        let program = c_object(&platform, &format!("trap_obstacles_{level}_main"), OBSTACLES_SOURCE);
        let objects = [halving.expect("the module generates"), program];
        let executable = executable_build(&platform, &format!("trap_obstacles_{level}"), &objects);
        for (argument, stdout, stderr) in [
            ("none", "kept", TRAP),
            ("input_read", "kept", TRAP),
            ("output_held", "", TRAP),
            // Whatever the program did with the signal the time limit takes, blocked in every thread, one signal
            // waiting already, among it: the flush is neither cut short nor without its limit.
            ("alarm_blocked", "kept", TRAP),
            ("alarm_handled", "kept", TRAP),
            ("output_held_alarm_blocked", "", TRAP),
            ("output_held_alarm_ignored", "", TRAP),
            ("output_held_alarm_handled", "", TRAP),
            ("output_held_alarm_waited", "", TRAP),
            ("output_full", "", TRAP),
            ("error_full", "kept", ""),
            ("second_thread", "kept", TRAP),
            ("both_threads", "kept", TRAP),
        ] {
            let command = ProcessCommand {
                program: executable.clone(),
                arguments: vec![argument.to_owned()],
                directory: None,
                environment: Vec::new(),
            };
            let run = platform.processes.run(&crate::process::core_limited(&command)).expect("the program runs");
            let (written, reported) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
            assert_eq!((run.code, &*written, &*reported), (Some(101), stdout, stderr), "{level}: {argument}");
        }
    }
}
