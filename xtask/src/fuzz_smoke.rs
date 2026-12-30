//! `cargo xtask fuzz-smoke`, COMPILER_SPEC, Fuzzing: every wrapper under `fuzz/fuzz_targets/` fuzzed at once, for a
//! fixed wall time that is longer at a phase gate. `cargo xtask fuzz <target> [input]` runs one of them by hand, until
//! it finds an input or over the one given, or over a directory of them in one process.
//!
//! `fuzz_smoke_run` runs these steps:
//!
//! 1. `wrappers_checked_read` lists the wrappers and holds them to `crates/fuzz/src/targets.rs`: a target with a body
//!    has one, a gate stub has none, and each names the features its body reaches, so no part of a body is left out.
//! 2. `toolchain_read` finds the pinned nightly.
//! 3. `wrapper_build` builds each wrapper through cargo-fuzz.
//! 4. `target_parts_list` splits a target whose seeds outlast one process into parts, and `parts_fuzz` starts all parts
//!    of all wrappers through `part_run_start`, one libFuzzer process each.
//! 5. `runs_wait` waits for every run, kills the late ones and reads each outcome with `run_outcome`.
//! 6. `timeout_replay` runs an input that met the limit again, alone: only one that meets it there too is a failure.
//! 7. A part that such an input stopped goes back to step 4 for the time it has left, `PART_RESTARTS_MAX` times at most.
//! 8. `artifacts_empty_remove` clears the directory cargo-fuzz leaves behind.
//!
//! A failure is `ci: FAIL fuzz-smoke <part> <message>`, a part being `<target>` or, of a split one, `<target>-<index>`,
//! and the message names the input and the replay command. Build output, corpora, crash inputs and logs go under the
//! target directory's `fuzz/`; the sources of `examples/` and `std/` seed the corpus of each target that reads source,
//! those of `examples/` alone that of `language_server`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use harness::sim::{Environment, FUZZ_INPUTS_VARIABLE, RealEnvironment, ci_gate};

use syn::visit::Visit;

use crate::ci::environment_enter;
use crate::commands::command_usage;
use crate::{Failures, file_read, files_collect, stdout_write, toml_parse};

const STEP: &str = "fuzz-smoke";
/// The fuzzing toolchain of COMPILER_SPEC, Fuzzing: the devenv's variable naming its directory, and the version its
/// `rustc` prints.
const FUZZ_TOOLCHAIN: &str = "nightly-2026-12-19";
const FUZZ_TOOLCHAIN_VARIABLE: &str = "NYA_FUZZ_TOOLCHAIN";
const FUZZ_RUSTC_VERSION: &str = "rustc 1.103.0-nightly";
const MANIFEST_PATH: &str = "fuzz/Cargo.toml";
const TARGETS_PATH: &str = "crates/fuzz/src/targets.rs";
const WRAPPERS_PATH: &str = "fuzz/fuzz_targets";
const SEED_CORPUS_PATHS: &[&str] = &["examples", "lib/std", "lib/language"];
const SOURCE_EXTENSION: &str = "nl";
/// The targets that read an input as a generator's seed and shape, or `memory`'s as a list of steps: a source file is
/// one more random input to them, at the cost of a run, so none of `SEED_CORPUS_PATHS` is read for them.
const SEED_READING_TARGETS: &[&str] = &["bind", "codegen", "memory", "shader"];
/// The target that runs whole editor sessions, each loading what its document reaches: a file of `std/` reaches 189 of
/// them in the median, past `INPUT_SECONDS_LIMIT` under the sanitizer, so it starts from the examples alone.
const SESSION_TARGET: &str = "language_server";
const SESSION_CORPUS_PATHS: &[&str] = &["examples"];
/// The targets that keep a program from input to input, `crates/fuzz/src/kept.rs`, and free it when the process ends:
/// LeakSanitizer looks for leaks there alone, since between two inputs it reports what the program still holds.
const PROGRAM_KEEPING_TARGETS: &[&str] = &["check", "expand", "query"];
/// How many processes share the seeds of such a target: each seed costs it the check of a program, and libFuzzer runs
/// every seed before it looks at its time. Fixed, so that a seed shares its process with the same ones everywhere.
const PROGRAM_KEEPING_PARTS: usize = 4;
const LEAKS_AT_EXIT_FLAG: &str = "-detect_leaks=0";
/// cargo-fuzz passes its own `-artifact_prefix` naming `<this>/<target>/` before ours, and creates that directory;
/// ours wins, so the directory stays empty and is removed after the run.
const CARGO_FUZZ_ARTIFACTS_PATH: &str = "fuzz/artifacts";
const SANITIZER: &str = "address";
/// Each wrapper's run, PROJECT_SPEC, Development: 30 s, and the hour of fuzzing at a phase gate.
const RUN_SECONDS: u64 = 30;
const GATE_RUN_SECONDS: u64 = 3600;
/// An input running longer is a hang, the limit `tests/fuzz/fuzz.rs` gives the in-tree mutator.
const INPUT_SECONDS_LIMIT: u64 = 10;
/// When such an input is killed once it runs without the others. One that ends before that fails as well where it took
/// `INPUT_SECONDS_LIMIT`, and then its time is known.
const INPUT_ALONE_SECONDS_LIMIT: u64 = 30;
/// The most that a replay takes with all the inputs that ran before the one it is for.
const REPLAY_SECONDS_MAX: u64 = 600;
/// How often a part starts again after an input that ran past the limit beside the other runs alone.
const PART_RESTARTS_MAX: usize = 3;
/// A run still going this long past its budget and one input's limit is killed: libFuzzer itself hangs.
const RUN_SECONDS_GRACE: u64 = 60;
/// How libFuzzer names the input of a timeout, and one that it only reports as slow.
const TIMEOUT_INPUT: &str = "timeout-";
const SLOW_INPUT: &str = "slow-unit-";
const POLL_INTERVAL: Duration = Duration::from_millis(100);

// ------------------------------------------------------------------------------------------------------------ commands

pub fn fuzz_smoke_run(arguments: &[String]) -> Result<(), Failures> {
    if let Some(argument) = arguments.first() {
        return Err(Failures::one("xtask", STEP, format!("takes no argument, {argument} given")));
    }
    let environment = RealEnvironment::new();
    let wrappers = wrappers_checked_read()?;
    let toolchain = toolchain_read(STEP, &environment)?;
    let directory = output_directory(&environment);
    let mut failures = Failures::default();
    let mut built = Vec::new();
    for wrapper in &wrappers {
        match wrapper_build(wrapper, &toolchain, &directory) {
            Ok(()) => built.push(wrapper),
            Err(message) => failures.push(STEP, &wrapper.name, message),
        }
    }
    let seconds = if ci_gate(&environment) { GATE_RUN_SECONDS } else { RUN_SECONDS };
    let mut parts = Vec::new();
    for wrapper in &built {
        for part in target_parts_list(&wrapper.name) {
            parts.push(FuzzedPart { wrapper, part, seconds, restarts: 0 });
        }
    }
    let part_start =
        |fuzzed: &FuzzedPart<'_>| part_run_start(fuzzed.wrapper, &fuzzed.part, &toolchain, &directory, fuzzed.seconds);
    let replay_command = |wrapper: &Wrapper| cargo_fuzz_command("run", wrapper, &toolchain, &directory);
    let runner = PartRunner { directory: &directory, part_start, replay_command };
    let summaries = parts_fuzz(parts, &runner, &mut failures);
    stdout_write("xtask", &summaries)?;
    for wrapper in built {
        if let Err(message) = artifacts_empty_remove(Path::new(CARGO_FUZZ_ARTIFACTS_PATH), &wrapper.name) {
            failures.push(STEP, &wrapper.name, message);
        }
    }
    failures.into_result()
}

/// `fuzz <target> [input]`: fuzzes one wrapper under `fence` until it finds an input or is interrupted, or runs it over
/// the one input, the replay a `fuzz-smoke` finding prints.
pub fn fuzz_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    let [target, inputs @ ..] = arguments else { return Err(fuzz_usage()) };
    if inputs.len() > 1 {
        return Err(fuzz_usage());
    }
    let wrappers = wrapper_names_list()?;
    if !wrappers.contains(target) {
        return Err(Failures::one("fuzz", target, format!("is no wrapper, one of {}", wrappers.join(", "))));
    }
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    let environment = RealEnvironment::new();
    let toolchain = toolchain_read("fuzz", &environment)?;
    let directory = output_directory(&environment);
    let wrappers = manifest_wrappers_check(&file_read(MANIFEST_PATH)?, &wrappers)?;
    let failure = |message: String| Failures::one("fuzz", target, message);
    let wrapper = wrappers.iter().find(|wrapper| wrapper.name == *target);
    let wrapper = wrapper.ok_or_else(|| failure(format!("has no [[bin]] in {MANIFEST_PATH}")))?;
    let mut command = match inputs.first() {
        Some(input) => {
            let mut command = cargo_fuzz_command("run", wrapper, &toolchain, &directory);
            command.args(replayed_inputs_list(Path::new(input)).map_err(failure)?);
            command.arg("--").args(leak_flags(target));
            command
        }
        None => corpus_run_command(wrapper, &TargetPart::whole(target), &toolchain, &directory).map_err(failure)?,
    };
    let status = command.status().map_err(|error| failure(format!("cargo fuzz run does not start: {error}")))?;
    artifacts_empty_remove(Path::new(CARGO_FUZZ_ARTIFACTS_PATH), target).map_err(failure)?;
    if status.success() { Ok(ExitCode::SUCCESS) } else { Err(failure(format!("cargo fuzz run exited with {status}"))) }
}

fn fuzz_usage() -> Failures {
    Failures::one("xtask", "fuzz", command_usage("fuzz"))
}

// ------------------------------------------------------------------------------------------------------------ wrappers

/// A wrapper and the features its `[[bin]]` requires.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wrapper {
    name: String,
    features: Vec<String>,
}

/// The wrappers of `fuzz/`, checked against its manifest and the targets' bodies.
fn wrappers_checked_read() -> Result<Vec<Wrapper>, Failures> {
    let names = wrapper_names_list()?;
    let wrappers = manifest_wrappers_check(&file_read(MANIFEST_PATH)?, &names)?;
    let targets = targets_parse(&file_read(TARGETS_PATH)?)?;
    let failures = wrappers_match_targets_check(&targets, &wrappers);
    failures.into_result().map(|()| wrappers)
}

/// The wrappers' names, `fuzz/fuzz_targets/<name>.rs`, sorted.
fn wrapper_names_list() -> Result<Vec<String>, Failures> {
    let failure = |error| Failures::one(STEP, WRAPPERS_PATH, error);
    let mut names = Vec::new();
    for entry in fs::read_dir(WRAPPERS_PATH).map_err(failure)? {
        let path = entry.map_err(failure)?.path();
        if path.extension().is_some_and(|extension| extension == "rs")
            && let Some(name) = path.file_stem().and_then(|stem| stem.to_str())
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Each wrapper is a `[[bin]]` of its own name and path, and each `[[bin]]` a wrapper, so cargo-fuzz builds them all;
/// gives the wrappers with the features each requires, sorted.
fn manifest_wrappers_check(manifest: &str, targets: &[String]) -> Result<Vec<Wrapper>, Failures> {
    let table = toml_parse(MANIFEST_PATH, manifest)?;
    let bins = table.get("bin").and_then(toml::Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut failures = Failures::default();
    let mut wrappers = Vec::new();
    for target in targets {
        let path = format!("fuzz_targets/{target}.rs");
        let is_own = |bin: &&toml::Value| {
            bin_text(bin, "name") == Some(target.as_str()) && bin_text(bin, "path") == Some(path.as_str())
        };
        let Some(bin) = bins.iter().find(is_own) else {
            failures.push(STEP, target, format!("has no [[bin]] named {target} with path {path} in {MANIFEST_PATH}"));
            continue;
        };
        let required = bin.get("required-features").and_then(toml::Value::as_array).into_iter().flatten();
        let mut features: Vec<String> = required.filter_map(toml::Value::as_str).map(str::to_owned).collect();
        features.sort();
        wrappers.push(Wrapper { name: target.clone(), features });
    }
    for bin in bins {
        let name = bin_text(bin, "name");
        if name.is_some_and(|name| targets.iter().any(|target| target == name)) {
            continue;
        }
        let name = name.unwrap_or("a [[bin]] without a name");
        let path = bin_text(bin, "path").unwrap_or("no path");
        failures.push(STEP, MANIFEST_PATH, format!("{name}, {path}, is no wrapper under {WRAPPERS_PATH}/"));
    }
    failures.into_result().map(|()| wrappers)
}

fn bin_text<'a>(bin: &'a toml::Value, key: &str) -> Option<&'a str> {
    bin.get(key)?.as_str()
}

/// Each target with a body is wrapped, no open one is, COMPILER_SPEC, Fuzzing, and a wrapper requires the features its
/// target's body names, or the build leaves that part of it out.
fn wrappers_match_targets_check(targets: &BTreeMap<String, Target>, wrappers: &[Wrapper]) -> Failures {
    let mut failures = Failures::default();
    for (name, target) in targets.iter().filter(|(_, target)| !target.open) {
        let Some(wrapper) = wrappers.iter().find(|wrapper| wrapper.name == *name) else {
            failures.push(STEP, name, format!("has a body and no wrapper {WRAPPERS_PATH}/{name}.rs"));
            continue;
        };
        if wrapper.features != target.features {
            let message = format!(
                "requires the features {:?} in {MANIFEST_PATH}, and its body reaches {:?}",
                wrapper.features, target.features
            );
            failures.push(STEP, name, message);
        }
    }
    for wrapper in wrappers {
        let problem = match targets.get(&wrapper.name) {
            None => "wraps no function over bytes of",
            Some(target) if target.open => "wraps an open gate stub of",
            Some(_) => continue,
        };
        failures.push(STEP, &wrapper.name, format!("{problem} {TARGETS_PATH}"));
    }
    failures
}

// ------------------------------------------------------------------------------------------------------------- targets

/// A fuzz target, a public function of `targets.rs` over bytes alone.
#[derive(Debug, PartialEq, Eq)]
struct Target {
    /// Whether it always ends in `not_supported`, itself or in a function of the file it always calls: a gate stub.
    open: bool,
    /// The features its body and the functions of the file it calls are compiled under.
    features: Vec<String>,
}

fn targets_parse(text: &str) -> Result<BTreeMap<String, Target>, Failures> {
    let file = syn::parse_file(text).map_err(|error| Failures::one(STEP, TARGETS_PATH, error))?;
    let mut functions = Vec::new();
    let mut bodies = BTreeMap::new();
    for item in &file.items {
        let syn::Item::Fn(function) = item else { continue };
        let mut body = FunctionBody::default();
        body.visit_item_fn(function);
        bodies.insert(function.sig.ident.to_string(), body);
        functions.push(function);
    }
    let mut targets = BTreeMap::new();
    for function in functions.into_iter().filter(|function| function_is_target(function)) {
        let name = function.sig.ident.to_string();
        let mut features = BTreeSet::new();
        for reached in functions_reached(&bodies, &name, |body| &body.calls) {
            if let Some(body) = bodies.get(&reached) {
                features.extend(body.features.iter().cloned());
            }
        }
        let open = functions_reached(&bodies, &name, |body| &body.calls_certain).contains("not_supported");
        targets.insert(name, Target { open, features: features.into_iter().collect() });
    }
    Ok(targets)
}

/// Whether a function is public and takes bytes, `&[u8]`, alone.
fn function_is_target(function: &syn::ItemFn) -> bool {
    let is_public = matches!(function.vis, syn::Visibility::Public(_));
    is_public && function.sig.inputs.len() == 1 && function.sig.inputs.iter().all(input_is_bytes)
}

fn input_is_bytes(input: &syn::FnArg) -> bool {
    let syn::FnArg::Typed(input) = input else { return false };
    let syn::Type::Reference(reference) = &*input.ty else { return false };
    let syn::Type::Slice(slice) = &*reference.elem else { return false };
    let syn::Type::Path(element) = &*slice.elem else { return false };
    element.path.is_ident("u8")
}

/// The names of `name` and of the functions it reaches through `calls`, one `bodies` does not hold among them.
fn functions_reached(
    bodies: &BTreeMap<String, FunctionBody>,
    name: &str,
    calls: fn(&FunctionBody) -> &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut reached = BTreeSet::from([name.to_owned()]);
    let mut pending = vec![name.to_owned()];
    while let Some(name) = pending.pop() {
        let Some(body) = bodies.get(&name) else { continue };
        for call in calls(body) {
            if reached.insert(call.clone()) {
                pending.push(call.clone());
            }
        }
    }
    reached
}

/// What a function of `targets.rs` calls and which features its text is compiled under.
#[derive(Default)]
struct FunctionBody {
    calls: BTreeSet<String>,
    /// The calls made whenever the function runs, outside every branch, loop and closure and before any early exit.
    calls_certain: BTreeSet<String>,
    features: BTreeSet<String>,
    branch_depth: u32,
    /// Whether a `return` or a `?` stands before the expression, so what follows may not run.
    exited: bool,
}

impl FunctionBody {
    fn branch_visit(&mut self, visit: impl FnOnce(&mut Self)) {
        self.branch_depth += 1;
        visit(self);
        self.branch_depth -= 1;
    }

    /// A closure or an item inside the body, whose own exits leave the function running.
    fn closure_visit(&mut self, visit: impl FnOnce(&mut Self)) {
        let exited = self.exited;
        self.branch_visit(visit);
        self.exited = exited;
    }
}

impl Visit<'_> for FunctionBody {
    fn visit_attribute(&mut self, attribute: &syn::Attribute) {
        if let syn::Meta::List(list) = &attribute.meta
            && list.path.is_ident("cfg")
            && let Ok(feature) = syn::parse2::<syn::MetaNameValue>(list.tokens.clone())
            && feature.path.is_ident("feature")
            && let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(name), .. }) = &feature.value
        {
            self.features.insert(name.value());
        }
    }

    fn visit_expr_call(&mut self, call: &syn::ExprCall) {
        // Its arguments run first, and one may exit.
        syn::visit::visit_expr_call(self, call);
        if let syn::Expr::Path(path) = &*call.func
            && let Some(segment) = path.path.segments.last()
        {
            let name = segment.ident.to_string();
            if self.branch_depth == 0 && !self.exited {
                self.calls_certain.insert(name.clone());
            }
            self.calls.insert(name);
        }
    }

    fn visit_arm(&mut self, arm: &syn::Arm) {
        self.branch_visit(|body| syn::visit::visit_arm(body, arm));
    }

    fn visit_expr_closure(&mut self, closure: &syn::ExprClosure) {
        self.closure_visit(|body| syn::visit::visit_expr_closure(body, closure));
    }

    fn visit_item(&mut self, item: &syn::Item) {
        self.closure_visit(|body| syn::visit::visit_item(body, item));
    }

    fn visit_expr_return(&mut self, expression: &syn::ExprReturn) {
        syn::visit::visit_expr_return(self, expression);
        self.exited = true;
    }

    fn visit_expr_try(&mut self, expression: &syn::ExprTry) {
        syn::visit::visit_expr_try(self, expression);
        self.exited = true;
    }

    fn visit_local_init(&mut self, init: &syn::LocalInit) {
        self.visit_expr(&init.expr);
        if let Some((_, diverge)) = &init.diverge {
            self.branch_visit(|body| body.visit_expr(diverge));
        }
    }

    fn visit_expr_binary(&mut self, expression: &syn::ExprBinary) {
        expression.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        self.visit_expr(&expression.left);
        if matches!(expression.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            self.branch_visit(|body| body.visit_expr(&expression.right));
        } else {
            self.visit_expr(&expression.right);
        }
    }

    // A `break` leaves the rest of a loop's or a labelled block's body out.
    fn visit_expr_loop(&mut self, expression: &syn::ExprLoop) {
        self.branch_visit(|body| syn::visit::visit_expr_loop(body, expression));
    }

    fn visit_expr_block(&mut self, expression: &syn::ExprBlock) {
        if expression.label.is_some() {
            self.branch_visit(|body| syn::visit::visit_expr_block(body, expression));
        } else {
            syn::visit::visit_expr_block(self, expression);
        }
    }

    fn visit_expr_for_loop(&mut self, expression: &syn::ExprForLoop) {
        expression.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        self.visit_expr(&expression.expr);
        self.branch_visit(|body| body.visit_block(&expression.body));
    }

    fn visit_expr_while(&mut self, expression: &syn::ExprWhile) {
        expression.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        self.visit_expr(&expression.cond);
        self.branch_visit(|body| body.visit_block(&expression.body));
    }

    fn visit_expr_if(&mut self, expression: &syn::ExprIf) {
        expression.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        self.visit_expr(&expression.cond);
        self.branch_visit(|body| {
            body.visit_block(&expression.then_branch);
            if let Some((_, otherwise)) = &expression.else_branch {
                body.visit_expr(otherwise);
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------------------- cargo-fuzz

/// The pinned nightly: the directory of its programs, and its host triple, the explicit `--target` that keeps the
/// sanitizer flags out of build scripts.
struct Toolchain {
    programs: PathBuf,
    host: String,
}

/// Checks the devenv names the pinned nightly and that its `rustc` is the version the spec measured.
fn toolchain_read(step: &str, environment: &dyn Environment) -> Result<Toolchain, Failures> {
    let failure = |message: String| Failures::one(step, "toolchain", message);
    let directory = environment
        .variable(FUZZ_TOOLCHAIN_VARIABLE)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| failure(format!("{FUZZ_TOOLCHAIN_VARIABLE} unset: enter the devenv, devenv shell")))?;
    let programs = Path::new(&directory).join("bin");
    let named = format!("{FUZZ_TOOLCHAIN}'s rustc, {}/rustc,", programs.display());
    let output = Command::new(programs.join("rustc"))
        .arg("-vV")
        .output()
        .map_err(|error| failure(format!("{named} does not run: {error}")))?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or_default().to_owned();
        return Err(failure(format!("{named} fails: {reason}")));
    }
    let version = text.lines().next().unwrap_or_default();
    if !version.starts_with(FUZZ_RUSTC_VERSION) {
        return Err(failure(format!("{FUZZ_TOOLCHAIN} prints {version}, {FUZZ_RUSTC_VERSION} required")));
    }
    let host = text.lines().find_map(|line| line.strip_prefix("host: ")).map(str::to_owned);
    let host = host.ok_or_else(|| failure(format!("{named} names no host under -vV")))?;
    Ok(Toolchain { programs, host })
}

/// `fuzz/` under the target directory the workspace builds into.
fn output_directory(environment: &dyn Environment) -> PathBuf {
    let target = environment.variable("CARGO_TARGET_DIR").unwrap_or_else(|| "target".to_owned());
    Path::new(&target).join("fuzz")
}

/// `cargo fuzz <command> <target>` on the nightly with the flags every invocation shares. The `CARGO` that `cargo
/// xtask` sets names the stable cargo, so it is removed, and the nightly's programs come first on `PATH`: nothing under
/// cargo-fuzz runs the stable one.
fn cargo_fuzz_command(command: &str, wrapper: &Wrapper, toolchain: &Toolchain, directory: &Path) -> Command {
    let mut path = toolchain.programs.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let mut cargo = Command::new(toolchain.programs.join("cargo"));
    cargo
        .env_remove("CARGO")
        .env("PATH", path)
        .env("RUSTC", toolchain.programs.join("rustc"))
        .args(["fuzz", command, "--sanitizer", SANITIZER, "--target", &toolchain.host, "--target-dir"])
        .arg(directory.join("build"))
        .args(features_arguments(wrapper))
        .arg(&wrapper.name);
    cargo
}

/// `--features <list>` for a wrapper that requires some.
fn features_arguments(wrapper: &Wrapper) -> Vec<String> {
    if wrapper.features.is_empty() { Vec::new() } else { vec!["--features".to_owned(), wrapper.features.join(",")] }
}

fn wrapper_build(wrapper: &Wrapper, toolchain: &Toolchain, directory: &Path) -> Result<(), String> {
    let output = cargo_fuzz_command("build", wrapper, toolchain, directory)
        .output()
        .map_err(|error| format!("cargo fuzz build does not run: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = stderr
        .lines()
        .find(|line| line.starts_with("error"))
        .or_else(|| stderr.lines().rev().find(|line| !line.trim().is_empty()))
        .unwrap_or("no output");
    Err(format!("does not build: {reason}"))
}

/// One libFuzzer process of a target: it starts from every `count`-th seed, the first at `index`, and its corpus, seeds
/// and last inputs stand under `name`, so no part runs what another found.
#[derive(Debug, PartialEq, Eq)]
struct TargetPart {
    name: String,
    index: usize,
    count: usize,
}

impl TargetPart {
    fn whole(target: &str) -> Self {
        Self { name: target.to_owned(), index: 0, count: 1 }
    }
}

/// The parts `fuzz-smoke` runs a target in; together they start from each seed once.
fn target_parts_list(target: &str) -> Vec<TargetPart> {
    if !PROGRAM_KEEPING_TARGETS.contains(&target) {
        return vec![TargetPart::whole(target)];
    }
    let count = PROGRAM_KEEPING_PARTS;
    (0..count).map(|index| TargetPart { name: format!("{target}-{index}"), index, count }).collect()
}

/// `cargo fuzz run` of a part of a wrapper over its corpus and its seeds, ready for more libFuzzer flags.
fn corpus_run_command(
    wrapper: &Wrapper,
    part: &TargetPart,
    toolchain: &Toolchain,
    directory: &Path,
) -> Result<Command, String> {
    let corpora = directory.join("corpus");
    let corpus = corpora.join(&part.name);
    let artifacts = directory.join("artifacts").join(&wrapper.name);
    let inputs = inputs_directory(directory, &part.name);
    let seeds = directory.join("seeds").join(&part.name);
    // The inputs of the run before would stand among this one's.
    directory_empty(&inputs)?;
    for path in [&corpus, &artifacts] {
        fs::create_dir_all(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let mut files = seed_sources_list(seed_corpus_paths(&wrapper.name))?;
    files.extend(corpus_shared_list(&corpora, &wrapper.name, part)?);
    seeds_write(&files, part, &seeds)?;
    let mut command = cargo_fuzz_command("run", wrapper, toolchain, directory);
    command
        .env(FUZZ_INPUTS_VARIABLE, &inputs)
        .arg(&corpus)
        .arg(&seeds)
        .arg("--")
        .arg(format!("-timeout={INPUT_SECONDS_LIMIT}"))
        .arg(format!("-artifact_prefix={}/", artifacts.display()))
        .args(leak_flags(&wrapper.name));
    Ok(command)
}

/// The directories whose files seed a target's corpus.
fn seed_corpus_paths(target: &str) -> &'static [&'static str] {
    match target {
        SESSION_TARGET => SESSION_CORPUS_PATHS,
        _ if SEED_READING_TARGETS.contains(&target) => &[],
        _ => SEED_CORPUS_PATHS,
    }
}

/// The nya sources under `paths`, in the order of their paths, the same in every checkout: libFuzzer reads every file
/// of a directory, and a program built where its source stands leaves its `out/` there.
fn seed_sources_list(paths: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for path in paths {
        files_collect(Path::new(path), &mut files)?;
    }
    files.retain(|file| file.extension().is_some_and(|extension| extension == SOURCE_EXTENSION));
    Ok(files)
}

/// The corpus under the target's own name, for the parts of a target to share: what `cargo xtask fuzz <target>` found
/// by hand, and what this command found while the target was one process. A whole target has it as its own corpus.
fn corpus_shared_list(corpora: &Path, target: &str, part: &TargetPart) -> Result<Vec<PathBuf>, String> {
    let shared = corpora.join(target);
    let mut files = Vec::new();
    if part.name != target && shared.is_dir() {
        files_collect(&shared, &mut files)?;
    }
    Ok(files)
}

/// Writes the part's share of `files` anew into `seeds`, each under its place among them.
fn seeds_write(files: &[PathBuf], part: &TargetPart, seeds: &Path) -> Result<(), String> {
    directory_empty(seeds)?;
    for (index, file) in files.iter().enumerate().skip(part.index).step_by(part.count) {
        let seed = seeds.join(format!("{index:010}"));
        fs::copy(file, &seed).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(())
}

/// Makes `path` a directory without a file, whatever an earlier run left there.
fn directory_empty(path: &Path) -> Result<(), String> {
    let failure = |error| format!("{}: {error}", path.display());
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(failure(error)),
        _ => {}
    }
    fs::create_dir_all(path).map_err(failure)
}

/// What libFuzzer is told of leaks: nothing for a target that frees after each input all it allocated.
fn leak_flags(target: &str) -> &'static [&'static str] {
    if PROGRAM_KEEPING_TARGETS.contains(&target) { &[LEAKS_AT_EXIT_FLAG] } else { &[] }
}

/// Where the last inputs of a part's run stand, in the order they ran; empty for a target that keeps nothing between
/// them.
fn inputs_directory(directory: &Path, part: &str) -> PathBuf {
    directory.join("inputs").join(part)
}

/// The files of `input`, by name, when it is a directory of inputs that ran one after the other, else itself.
fn replayed_inputs_list(input: &Path) -> Result<Vec<PathBuf>, String> {
    if !input.is_dir() {
        return Ok(vec![input.to_owned()]);
    }
    let entries = fs::read_dir(input).and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect());
    let mut inputs: Vec<PathBuf> = entries.map_err(|error| format!("{}: {error}", input.display()))?;
    if inputs.is_empty() {
        return Err(format!("{} holds no input", input.display()));
    }
    inputs.sort();
    Ok(inputs)
}

/// A part of a wrapper being fuzzed: its name, its libFuzzer process, the log both cargo-fuzz and libFuzzer write, the
/// command that replays one input of it, and where its last inputs stand.
struct PartRun {
    part: String,
    child: Child,
    started: Instant,
    log_path: PathBuf,
    replay: String,
    inputs: PathBuf,
}

fn part_run_start(
    wrapper: &Wrapper,
    part: &TargetPart,
    toolchain: &Toolchain,
    directory: &Path,
    seconds: u64,
) -> Result<PartRun, String> {
    let logs = directory.join("logs");
    fs::create_dir_all(&logs).map_err(|error| format!("{}: {error}", logs.display()))?;
    let log_path = logs.join(format!("{}.log", part.name));
    let log = fs::File::create(&log_path).map_err(|error| format!("{}: {error}", log_path.display()))?;
    let log_copy = log.try_clone().map_err(|error| format!("{}: {error}", log_path.display()))?;
    let mut command = corpus_run_command(wrapper, part, toolchain, directory)?;
    command.arg(format!("-max_total_time={seconds}")).stdin(Stdio::null()).stdout(log).stderr(log_copy);
    let child = command.spawn().map_err(|error| format!("cargo fuzz run does not start: {error}"))?;
    let replay = format!("cargo xtask fuzz {}", wrapper.name);
    let inputs = inputs_directory(directory, &part.name);
    Ok(PartRun { part: part.name.clone(), child, started: Instant::now(), log_path, replay, inputs })
}

// ------------------------------------------------------------------------------------------------------------ outcomes

/// A part to fuzz for `seconds`, and how often it was started again.
struct FuzzedPart<'wrapper> {
    wrapper: &'wrapper Wrapper,
    part: TargetPart,
    seconds: u64,
    restarts: usize,
}

/// Starts the run of a part, and the command that replays inputs of a wrapper.
struct PartRunner<'run, Start, Replay> {
    directory: &'run Path,
    part_start: Start,
    replay_command: Replay,
}

/// Fuzzes all parts at once and gives a line for each run that found nothing. A part that an input stopped which is
/// slow beside the other runs alone starts again with the other such parts: libFuzzer reads the seeds after that input
/// and fuzzes for the seconds that were left.
fn parts_fuzz<'wrapper, Start, Replay>(
    mut parts: Vec<FuzzedPart<'wrapper>>,
    runner: &PartRunner<'_, Start, Replay>,
    failures: &mut Failures,
) -> String
where
    Start: Fn(&FuzzedPart<'wrapper>) -> Result<PartRun, String>,
    Replay: Fn(&Wrapper) -> Command,
{
    let mut summaries = String::new();
    while !parts.is_empty() {
        let mut runs = Vec::new();
        for fuzzed in &parts {
            match (runner.part_start)(fuzzed) {
                Ok(run) => runs.push(run),
                Err(message) => failures.push(STEP, &fuzzed.part.name, message),
            }
        }
        let seconds = parts.iter().map(|fuzzed| fuzzed.seconds).max().unwrap_or(0);
        let deadline = Instant::now() + Duration::from_secs(seconds + INPUT_SECONDS_LIMIT + RUN_SECONDS_GRACE);
        let mut ended = runs_wait(runs, deadline);
        let mut stopped = Vec::new();
        for mut fuzzed in parts {
            let name = &fuzzed.part.name;
            let Some(run) = ended.remove(name) else { continue };
            let message = match run.outcome {
                Ok(summary) => {
                    summaries.push_str(&format!("{STEP} {name}: {summary}\n"));
                    continue;
                }
                Err(message) => message,
            };
            let command = (runner.replay_command)(fuzzed.wrapper);
            let replay = PartReplay { command, target: &fuzzed.wrapper.name, part: name, directory: runner.directory };
            match timeout_replay(replay, message) {
                Ok(summary) if fuzzed.restarts < PART_RESTARTS_MAX => {
                    summaries.push_str(&format!("{STEP} {name}: {summary}\n"));
                    // libFuzzer takes 0 for no limit, and reads every seed whatever the time.
                    fuzzed.seconds = fuzzed.seconds.saturating_sub(run.seconds).max(1);
                    fuzzed.restarts += 1;
                    stopped.push(fuzzed);
                }
                Ok(summary) => {
                    let message = format!("{summary}; it stopped so after {PART_RESTARTS_MAX} more starts too");
                    failures.push(STEP, name, message);
                }
                Err(message) => failures.push(STEP, name, message),
            }
        }
        parts = stopped;
    }
    summaries
}

/// How a run ended, its summary or its failure, and after how many seconds.
struct RunEnd {
    outcome: Result<String, String>,
    seconds: u64,
}

/// Waits for every run, killing those past `deadline`, and gives the end of each, by part.
fn runs_wait(mut runs: Vec<PartRun>, deadline: Instant) -> BTreeMap<String, RunEnd> {
    let mut finished = BTreeMap::new();
    while !runs.is_empty() {
        let mut running = Vec::new();
        for mut run in runs {
            let status = match run.child.try_wait() {
                Ok(Some(status)) => Ok(status),
                Ok(None) if Instant::now() < deadline => {
                    running.push(run);
                    continue;
                }
                Ok(None) => Err(run_kill(&mut run.child)),
                Err(error) => Err(format!("cannot be waited for: {error}")),
            };
            let outcome = run_outcome(&run.log_path, &run.replay, status)
                .map_err(|message| inputs_replay_add(message, &run.replay, &run.inputs));
            finished.insert(run.part, RunEnd { outcome, seconds: run.started.elapsed().as_secs() });
        }
        runs = running;
        if !runs.is_empty() {
            std::thread::sleep(POLL_INTERVAL);
        }
    }
    finished
}

/// What it takes to run inputs of a part again: `command` runs those that follow it.
struct PartReplay<'part> {
    command: Command,
    target: &'part str,
    part: &'part str,
    directory: &'part Path,
}

/// The outcome of a part whose run failed with `message`: where an input met the limit, that of its replay when no other
/// run is left, after the inputs that ran before it where the target keeps something between them.
fn timeout_replay(replay: PartReplay<'_>, message: String) -> Result<String, String> {
    let PartReplay { mut command, target, part, directory } = replay;
    let logs = directory.join("logs");
    let log = fs::read(logs.join(format!("{part}.log"))).unwrap_or_default();
    let Some(input) = log_timeout_input(&String::from_utf8_lossy(&log)) else { return Err(message) };
    let kept = inputs_directory(directory, part);
    let inputs = replayed_inputs_list(&kept).unwrap_or_else(|_| vec![input.clone()]);
    let log_path = logs.join(format!("{part}.alone.log"));
    let failure = |error: std::io::Error| format!("{message}; alone: {}: {error}", log_path.display());
    let log = fs::File::create(&log_path).map_err(failure)?;
    let log_copy = log.try_clone().map_err(failure)?;
    command.args(&inputs).arg("--").arg(format!("-timeout={INPUT_ALONE_SECONDS_LIMIT}")).args(leak_flags(target));
    let child = command.stdin(Stdio::null()).stdout(log).stderr(log_copy).spawn().map_err(failure)?;
    let replay = format!("cargo xtask fuzz {target}");
    let started = Instant::now();
    let run = PartRun { part: part.to_owned(), child, started, log_path: log_path.clone(), replay, inputs: kept };
    let deadline = started + Duration::from_secs(replay_seconds_max(inputs.len()));
    let alone = runs_wait(vec![run], deadline).remove(part).expect("the one run is waited for");
    alone.outcome.map_err(|alone| format!("{message}; alone: {alone}"))?;
    let log = fs::read(&log_path).map_err(failure)?;
    let seconds = log_input_seconds(&String::from_utf8_lossy(&log))
        .ok_or_else(|| format!("{message}; alone it did not run, log {}", log_path.display()))?;
    let times = format!(
        "input {} ran past {INPUT_SECONDS_LIMIT} s beside the other runs and takes {seconds:.1} s alone",
        input.display()
    );
    if seconds >= INPUT_SECONDS_LIMIT as f64 {
        return Err(format!("{message}; {times}, past the limit there too, log {}", log_path.display()));
    }
    Ok(format!("{times}, which the load of the machine explains, log {}", log_path.display()))
}

/// How long a replay of `inputs` inputs runs before it is killed.
fn replay_seconds_max(inputs: usize) -> u64 {
    (INPUT_ALONE_SECONDS_LIMIT * inputs as u64 + RUN_SECONDS_GRACE).min(REPLAY_SECONDS_MAX)
}

/// A failure's message with the replay of the inputs that led there, where the target wrote any.
fn inputs_replay_add(message: String, replay: &str, inputs: &Path) -> String {
    match replayed_inputs_list(inputs) {
        Ok(_) => format!("{message}; it and the inputs before it: {replay} {}", inputs.display()),
        Err(_) => message,
    }
}

/// Kills cargo-fuzz and every process under it, the libFuzzer process among them, and reaps cargo-fuzz. The runs stay
/// in xtask's process group, so an interrupt of `cargo xtask ci` reaches them too.
fn run_kill(child: &mut Child) -> String {
    let budget = "ran past its budget, its input limit and the grace";
    let mut problems = Vec::new();
    let descendants = descendants_list(child.id(), &mut problems);
    if !descendants.is_empty()
        && let Err(error) = Command::new("kill").arg("-KILL").arg("--").args(&descendants).status()
    {
        problems.push(format!("kill does not run: {error}"));
    }
    if let Err(error) = child.kill().and_then(|()| child.wait()) {
        problems.push(error.to_string());
    }
    if problems.is_empty() {
        return format!("{budget} and was killed");
    }
    format!("{budget} and could not be killed: {}", problems.join(", "))
}

/// The ids of every process under `process`, a problem for each whose children cannot be listed.
fn descendants_list(process: u32, problems: &mut Vec<String>) -> Vec<String> {
    let mut descendants = Vec::new();
    let mut pending = VecDeque::from([process.to_string()]);
    while let Some(process) = pending.pop_front() {
        match children_list(&process) {
            Ok(children) => {
                descendants.extend(children.iter().cloned());
                pending.extend(children);
            }
            Err(message) => problems.push(message),
        }
    }
    descendants
}

/// The ids of the processes whose parent is `process`, through `pgrep -P`, which exits with 1 when there is none.
fn children_list(process: &str) -> Result<Vec<String>, String> {
    let output =
        Command::new("pgrep").args(["-P", process]).output().map_err(|error| format!("pgrep does not run: {error}"))?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(format!("pgrep -P {process} exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).split_whitespace().map(str::to_owned).collect())
}

/// A run's outcome from its exit and its log; a log that cannot be read is named with its error in place of the detail
/// it would give.
fn run_outcome(log_path: &Path, replay: &str, status: Result<ExitStatus, String>) -> Result<String, String> {
    let log_named = format!("log {}", log_path.display());
    let log = fs::read(log_path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|error| format!("{}: {error}", log_path.display()));
    let status = match status {
        Ok(status) => status,
        Err(message) => return Err(format!("{message}, {}", log.err().unwrap_or(log_named))),
    };
    match log {
        Ok(log) if status.success() => {
            let done = log_runs_done(&log).unwrap_or_else(|| "passed".to_owned());
            Ok(format!("{done}, {log_named}"))
        }
        Ok(log) => Err(format!("{}, {log_named}", log_finding_describe(&log, replay, status))),
        Err(log_error) if status.success() => Ok(format!("passed, log unreadable: {log_error}")),
        Err(log_error) => Err(format!("cargo fuzz run exited with {status}, {log_error}")),
    }
}

/// libFuzzer's closing `Done <n> runs in <s> second(s)`.
fn log_runs_done(log: &str) -> Option<String> {
    log.lines().rev().find_map(|line| line.strip_prefix("Done ")).map(|done| done.trim().to_owned())
}

/// The input libFuzzer wrote because it ran past the limit.
fn log_timeout_input(log: &str) -> Option<PathBuf> {
    log.lines().find(|line| line.starts_with("SUMMARY: libFuzzer: timeout"))?;
    log_inputs(log).find(|input| input_name_starts(input, TIMEOUT_INPUT)).map(PathBuf::from)
}

/// The input libFuzzer wrote for its finding.
fn log_input(log: &str) -> Option<&str> {
    log_inputs(log).find(|input| !input_name_starts(input, SLOW_INPUT))
}

/// Every input libFuzzer wrote, in order; the slow ones among them are no finding.
fn log_inputs(log: &str) -> impl Iterator<Item = &str> {
    log.lines().filter_map(|line| line.split("Test unit written to ").nth(1)).map(str::trim)
}

fn input_name_starts(input: &str, kind: &str) -> bool {
    Path::new(input).file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with(kind))
}

/// The time of the last input of a replay, from libFuzzer's `Executed <input> in <n> ms`.
fn log_input_seconds(log: &str) -> Option<f64> {
    let line = log.lines().rev().find(|line| line.starts_with("Executed "))?;
    let milliseconds: u32 = line.strip_suffix(" ms")?.rsplit(' ').next()?.parse().ok()?;
    Some(f64::from(milliseconds) / 1000.0)
}

/// One line from a failed run's log: libFuzzer's or the sanitizer's summary, the panic's place and message, and the
/// input libFuzzer wrote with the command that replays it.
fn log_finding_describe(log: &str, replay: &str, status: ExitStatus) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let mut parts = Vec::new();
    match lines.iter().rev().find_map(|line| line.strip_prefix("SUMMARY: ")) {
        Some(summary) => parts.push(summary.to_owned()),
        None => parts.push(format!("cargo fuzz run exited with {status}")),
    }
    if let Some(index) = lines.iter().position(|line| line.contains(" panicked at ")) {
        let place = lines[index].split(" panicked at ").nth(1).unwrap_or_default().trim_end_matches(':');
        let message = lines.get(index + 1).map_or("", |line| line.trim());
        parts.push(format!("panicked at {place} {message}").trim_end().to_owned());
    }
    if let Some(input) = log_input(log) {
        parts.push(format!("input {input}, replay {replay} {input}"));
    }
    parts.join("; ")
}

/// Removes `<artifacts>/<target>/`, then `<artifacts>/`, each only while empty: a by-hand `cargo fuzz run` writes its
/// findings there, and they stay.
fn artifacts_empty_remove(artifacts: &Path, target: &str) -> Result<(), String> {
    for path in [artifacts.join(target).as_path(), artifacts] {
        match fs::remove_dir(path) {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    const MANIFEST: &str =
        "[package]\nname = \"nya-fuzz\"\n\n[[bin]]\nname = \"lex\"\npath = \"fuzz_targets/lex.rs\"\n";

    const REPLAY: &str = "cargo xtask fuzz lex";

    fn failure_lines<Value>(result: Result<Value, Failures>) -> Vec<String> {
        result.err().map(|failures| failures.lines).unwrap_or_default()
    }

    fn wrapper(name: &str, features: &[&str]) -> Wrapper {
        Wrapper { name: name.to_owned(), features: features.iter().map(|feature| (*feature).to_owned()).collect() }
    }

    /// Bodies as `targets.rs` writes them: a stub, a stub behind the function it always calls, a target whose stub is
    /// one arm, one reaching the backend inside a function it catches, functions that are no target, and bodies whose
    /// stub a branch, an early return or a short circuit can leave out.
    const TARGETS: &str = "pub fn stub(_bytes: &[u8]) { not_supported(\"P2\") }\n\
        pub fn stub_behind(bytes: &[u8]) -> u8 { match compare(bytes, 1) { Ok(one) => one, Err(_) => panic!() } }\n\
        pub fn compare(_bytes: &[u8], _plant: u8) -> Result<u8, u8> { not_supported(\"P2\") }\n\
        pub fn armed(bytes: &[u8]) { match bytes.len() { 0 => not_supported(\"P5\"), _ => {} } }\n\
        pub fn check(bytes: &[u8]) { let ran = std::panic::catch_unwind(|| check_run(bytes)); }\n\
        fn check_run(_bytes: &[u8]) { #[cfg(feature = \"backend\")] for file in files() { lower(file); } }\n\
        #[cfg(feature = \"backend\")] pub fn codegen(bytes: &[u8]) { generate(bytes) }\n\
        fn private(_bytes: &[u8]) {}\n\
        pub fn diverging(bytes: &[u8]) { let Some(b) = bytes.first() else { not_supported(\"P5\") }; work(b); }\n\
        pub fn returning(bytes: &[u8]) { if bytes.len() > 9 { work(bytes); return; } not_supported(\"P5\") }\n\
        pub fn trying(bytes: &[u8]) -> Option<()> { work(bytes.first()?); not_supported(\"P5\") }\n\
        pub fn shorted(bytes: &[u8]) { let _ = bytes.is_empty() && not_supported(\"P5\"); }\n\
        pub fn labelled(bytes: &[u8]) { 'done: { if work(bytes) { break 'done; } not_supported(\"P5\") } }\n\
        pub fn stub_then(bytes: &[u8]) { stub(bytes); zoom(bytes); }\n\
        pub fn check_then(bytes: &[u8]) { check(bytes); zoom(bytes); }\n\
        pub fn stub_after(bytes: &[u8]) { each(|byte| { return byte; }); return not_supported(\"P5\"); }\n";

    #[test]
    fn targets_parse_tells_a_body_from_a_stub_and_reads_its_features() {
        let Ok(targets) = targets_parse(TARGETS) else { panic!("the targets parse") };
        let seen: Vec<(&str, bool, Vec<&str>)> = targets
            .iter()
            .map(|(name, target)| (name.as_str(), target.open, target.features.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            seen,
            [
                ("armed", false, vec![]),
                ("check", false, vec!["backend"]),
                ("check_then", false, vec!["backend"]),
                ("codegen", false, vec!["backend"]),
                ("diverging", false, vec![]),
                ("labelled", false, vec![]),
                ("returning", false, vec![]),
                ("shorted", false, vec![]),
                ("stub", true, vec![]),
                ("stub_after", true, vec![]),
                ("stub_behind", true, vec![]),
                ("stub_then", true, vec![]),
                ("trying", false, vec![]),
            ]
        );
    }

    #[test]
    fn wrappers_match_targets_check_fails_a_body_unwrapped_or_built_without_its_features_and_a_wrapped_stub() {
        let Ok(mut targets) = targets_parse(TARGETS) else { panic!("the targets parse") };
        targets.retain(|name, _| ["armed", "check", "codegen", "stub", "stub_behind"].contains(&name.as_str()));
        let whole = [wrapper("armed", &[]), wrapper("check", &["backend"]), wrapper("codegen", &["backend"])];
        assert!(wrappers_match_targets_check(&targets, &whole).lines.is_empty());
        let broken = [wrapper("armed", &[]), wrapper("check", &[]), wrapper("gone", &[]), wrapper("stub", &[])];
        assert_eq!(
            wrappers_match_targets_check(&targets, &broken).lines,
            [
                "ci: FAIL fuzz-smoke check requires the features [] in fuzz/Cargo.toml, and its body reaches \
                 [\"backend\"]",
                "ci: FAIL fuzz-smoke codegen has a body and no wrapper fuzz/fuzz_targets/codegen.rs",
                "ci: FAIL fuzz-smoke gone wraps no function over bytes of crates/fuzz/src/targets.rs",
                "ci: FAIL fuzz-smoke stub wraps an open gate stub of crates/fuzz/src/targets.rs",
            ]
        );
    }

    /// `cargo xtask ci fast` runs this too, so a body without its wrapper fails before the next `cargo xtask ci full`.
    #[test]
    fn the_repository_wraps_every_body_with_its_features() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let read = |path: &str| fs::read_to_string(root.join(path)).expect("the repository's file reads");
        let Ok(targets) = targets_parse(&read(TARGETS_PATH)) else { panic!("the targets parse") };
        let mut names: Vec<String> = fs::read_dir(root.join(WRAPPERS_PATH))
            .expect("the wrappers list")
            .map(|entry| entry.expect("an entry reads").path())
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
            .collect();
        names.sort();
        let wrappers = manifest_wrappers_check(&read(MANIFEST_PATH), &names)
            .unwrap_or_else(|failures| panic!("{:?}", failures.lines));
        let lines = wrappers_match_targets_check(&targets, &wrappers).lines;
        assert!(lines.is_empty() && targets["codegen"].features == ["backend"], "{lines:?}");
    }

    #[test]
    fn seed_corpus_paths_gives_source_to_the_targets_that_read_it_alone() {
        for target in SEED_READING_TARGETS {
            let path =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(WRAPPERS_PATH).join(format!("{target}.rs"));
            assert!(path.is_file(), "{target} is no wrapper");
            assert!(seed_corpus_paths(target).is_empty(), "{target}");
        }
        assert_eq!(seed_corpus_paths("check"), SEED_CORPUS_PATHS);
        assert_eq!(seed_corpus_paths(SESSION_TARGET), SESSION_CORPUS_PATHS);
    }

    #[test]
    fn seed_sources_list_takes_the_sources_and_leaves_what_a_build_wrote_beside_them() {
        let directory = std::env::temp_dir().join(format!("nya-fuzz-seeds-{}", std::process::id()));
        fs::create_dir_all(directory.join("hello/out/bin")).expect("the directory is made");
        let names =
            ["hello/main.nl", "window.nl", "box.nl", "hello/main.expected", "hello/out/bin/main", "hello/out/made.nl"];
        for name in names {
            fs::write(directory.join(name), name).expect("the file writes");
        }
        let path = directory.to_str().expect("the path is text");
        let ordered = ["box.nl", "hello/main.nl", "window.nl"].map(|name| directory.join(name));
        assert_eq!(seed_sources_list(&[path]), Ok(ordered.to_vec()));
        fs::remove_dir_all(&directory).expect("the directory is removed");
    }

    #[test]
    fn the_parts_of_a_target_share_its_seeds_and_what_was_found_by_hand() {
        assert_eq!(target_parts_list("lex"), [TargetPart::whole("lex")]);
        let directory = std::env::temp_dir().join(format!("nya-fuzz-parts-{}", std::process::id()));
        let [corpora, seeds] = ["corpus", "seeds"].map(|name| directory.join(name));
        for target in PROGRAM_KEEPING_TARGETS {
            let found = corpora.join(target);
            fs::create_dir_all(&found).expect("the directory is made");
            let files: Vec<PathBuf> = (0..11).map(|index| found.join(format!("{index:010}"))).collect();
            for file in &files {
                fs::write(file, file.to_str().expect("the path is text")).expect("the file writes");
            }
            assert_eq!(corpus_shared_list(&corpora, target, &TargetPart::whole(target)), Ok(Vec::new()));
            let parts = target_parts_list(target);
            let names: BTreeSet<&str> = parts.iter().map(|part| part.name.as_str()).collect();
            assert_eq!(names.len(), PROGRAM_KEEPING_PARTS, "two parts of one name share their directories");
            let mut started = Vec::new();
            for part in &parts {
                assert_eq!(corpus_shared_list(&corpora, target, part).as_ref(), Ok(&files));
                assert_eq!(seeds_write(&files, part, &seeds), Ok(()));
                for seed in replayed_inputs_list(&seeds).expect("each part has seeds") {
                    let file = PathBuf::from(fs::read_to_string(&seed).expect("the seed reads"));
                    assert_eq!(seed.file_name(), file.file_name(), "a seed keeps its number in every part");
                    started.push(file);
                }
            }
            started.sort();
            assert_eq!(started, files, "{target}: each once, and none of the part before");
        }
        fs::remove_dir_all(&directory).expect("the directory is removed");
    }

    #[test]
    fn leak_flags_leave_the_check_to_the_exit_of_the_targets_that_keep_a_program_alone() {
        let wrappers = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(WRAPPERS_PATH);
        for entry in fs::read_dir(wrappers).expect("the wrappers list") {
            let path = entry.expect("an entry reads").path();
            let target = path.file_stem().and_then(|stem| stem.to_str()).expect("a wrapper has a name");
            let wrapper = fs::read_to_string(&path).expect("the wrapper reads");
            let keeps_program = wrapper.contains("fuzz::kept::target_start");
            assert_eq!(leak_flags(target), if keeps_program { &[LEAKS_AT_EXIT_FLAG][..] } else { &[] }, "{target}");
        }
    }

    #[test]
    fn a_directory_of_inputs_replays_in_the_order_they_ran() {
        let directory = std::env::temp_dir().join(format!("nya-fuzz-inputs-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("the directory is made");
        let add = |message: &str| inputs_replay_add(message.to_owned(), REPLAY, &directory);
        assert_eq!(add("fails"), "fails", "a target that writes no input");
        let names = ["0000000010", "0000000009", "0000000100"];
        for name in names {
            fs::write(directory.join(name), name).expect("the input writes");
        }
        let one = directory.join(names[0]);
        assert_eq!(replayed_inputs_list(&one), Ok(vec![one]));
        let ordered = [names[1], names[0], names[2]].map(|name| directory.join(name));
        assert_eq!(replayed_inputs_list(&directory), Ok(ordered.to_vec()));
        let expected = format!("fails; it and the inputs before it: {REPLAY} {}", directory.display());
        assert_eq!(add("fails"), expected);
        fs::remove_dir_all(&directory).expect("the directory is removed");
    }

    #[test]
    fn manifest_wrappers_check_reads_each_wrapper_with_its_features() {
        assert_eq!(manifest_wrappers_check(MANIFEST, &["lex".to_owned()]).ok(), Some(vec![wrapper("lex", &[])]));
        let manifest = format!("{MANIFEST}required-features = [\"backend\"]\n");
        let wrappers = manifest_wrappers_check(&manifest, &["lex".to_owned()]).ok();
        assert_eq!(wrappers, Some(vec![wrapper("lex", &["backend"])]));
        assert_eq!(features_arguments(&wrapper("lex", &["backend"])), ["--features", "backend"]);
        assert!(features_arguments(&wrapper("lex", &[])).is_empty());
    }

    #[test]
    fn manifest_wrappers_check_fails_a_wrapper_without_its_bin_and_a_bin_without_its_wrapper() {
        let lines = failure_lines(manifest_wrappers_check(MANIFEST, &["parse".to_owned()]));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("ci: FAIL fuzz-smoke parse has no [[bin]] named parse"), "{}", lines[0]);
        assert!(lines[1].starts_with("ci: FAIL fuzz-smoke fuzz/Cargo.toml lex, fuzz_targets/lex.rs"), "{}", lines[1]);
    }

    #[test]
    fn manifest_wrappers_check_fails_a_bin_whose_path_is_not_the_wrapper() {
        let manifest = MANIFEST.replace("fuzz_targets/lex.rs", "elsewhere/lex.rs");
        let lines = failure_lines(manifest_wrappers_check(&manifest, &["lex".to_owned()]));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("with path fuzz_targets/lex.rs"), "{}", lines[0]);
    }

    #[test]
    fn artifacts_empty_remove_removes_only_empty_directories() {
        let root = std::env::temp_dir().join(format!("nya-xtask-artifacts-{}", std::process::id()));
        let artifacts = root.join("artifacts");
        fs::create_dir_all(artifacts.join("lex")).expect("the lex directory is made");
        fs::create_dir_all(artifacts.join("parse")).expect("the parse directory is made");
        fs::write(artifacts.join("parse").join("crash-ab12"), b"x").expect("the finding is written");
        assert_eq!(artifacts_empty_remove(&artifacts, "lex"), Ok(()));
        assert!(!artifacts.join("lex").exists());
        assert_eq!(artifacts_empty_remove(&artifacts, "parse"), Ok(()));
        assert!(artifacts.join("parse").join("crash-ab12").exists());
        fs::remove_dir_all(artifacts.join("parse")).expect("the finding is removed");
        assert_eq!(artifacts_empty_remove(&artifacts, "parse"), Ok(()));
        assert!(!artifacts.exists());
        assert_eq!(artifacts_empty_remove(&artifacts, "lex"), Ok(()));
        fs::remove_dir(&root).expect("the scratch root is empty");
    }

    #[test]
    fn run_kill_kills_the_child_and_the_processes_under_it() {
        let mut child = Command::new("sh")
            .args(["-c", "sleep 600 & echo $!; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh starts");
        let mut line = String::new();
        let stdout = child.stdout.take().expect("the stdout is piped");
        std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line).expect("sh names its sleep");
        let sleep = line.trim().to_owned();
        assert!(run_kill(&mut child).ends_with("and was killed"));
        assert!(child.try_wait().expect("sh is waited for").is_some());
        let mut gone = false;
        for _ in 0..50 {
            let state = fs::read_to_string(format!("/proc/{sleep}/stat")).unwrap_or_default();
            if state.is_empty() || state.split_whitespace().nth(2) == Some("Z") {
                gone = true;
                break;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        assert!(gone, "the sleep under sh, {sleep}, still runs");
    }

    #[test]
    fn run_outcome_reads_the_log_and_names_one_it_cannot_read() {
        let root = std::env::temp_dir().join(format!("nya-xtask-outcome-{}", std::process::id()));
        fs::create_dir_all(&root).expect("the scratch root is made");
        let log_path = root.join("lex.log");
        fs::write(&log_path, "SUMMARY: libFuzzer: timeout\nDone 12 runs in 1 second(s)\n").expect("the log is written");
        let named = format!("log {}", log_path.display());
        assert_eq!(
            run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(0))),
            Ok(format!("12 runs in 1 second(s), {named}"))
        );
        assert_eq!(
            run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(70 << 8))),
            Err(format!("libFuzzer: timeout, {named}"))
        );
        assert_eq!(run_outcome(&log_path, REPLAY, Err("killed".to_owned())), Err(format!("killed, {named}")));
        fs::remove_file(&log_path).expect("the log is removed");
        let unreadable = run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(1 << 8)));
        let unreadable = unreadable.expect_err("a failed run stays failed");
        assert!(unreadable.starts_with("cargo fuzz run exited with exit status: 1, "), "{unreadable}");
        assert!(unreadable.contains(&format!("{}: ", log_path.display())), "{unreadable}");
        let passed = run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(0))).expect("a passed run stays passed");
        assert!(passed.starts_with(&format!("passed, log unreadable: {}: ", log_path.display())), "{passed}");
        let killed = run_outcome(&log_path, REPLAY, Err("killed".to_owned())).expect_err("a killed run is failed");
        assert!(killed.starts_with(&format!("killed, {}: ", log_path.display())), "{killed}");
        fs::remove_dir(&root).expect("the scratch root is empty");
    }

    #[test]
    fn log_runs_done_reads_the_closing_line() {
        let log = "#3\tINITED cov: 157\nDone 660333 runs in 31 second(s)\n";
        assert_eq!(log_runs_done(log).as_deref(), Some("660333 runs in 31 second(s)"));
        assert_eq!(log_runs_done("INFO: Seed: 1\n"), None);
    }

    #[test]
    fn log_finding_describe_names_the_panic_and_the_replay() {
        let log = "INFO: Seed: 7\n\
            thread '<unnamed>' panicked at crates/fuzz/src/targets.rs:10:5:\n\
            assertion `left == right` failed: the tokens' texts concatenate to the input\n\
            ==1== ERROR: libFuzzer: deadly signal\n\
            artifact_prefix='target/fuzz/artifacts/lex/'; Test unit written to target/fuzz/artifacts/lex/crash-ab12\n\
            SUMMARY: libFuzzer: deadly signal\n";
        let described = log_finding_describe(log, REPLAY, ExitStatus::from_raw(77 << 8));
        assert_eq!(
            described,
            "libFuzzer: deadly signal; panicked at crates/fuzz/src/targets.rs:10:5 assertion `left == right` failed: \
             the tokens' texts concatenate to the input; input target/fuzz/artifacts/lex/crash-ab12, replay \
             cargo xtask fuzz lex target/fuzz/artifacts/lex/crash-ab12"
        );
    }

    #[test]
    fn log_finding_describe_names_a_timeout_and_a_silent_exit() {
        let log = "ALARM: working on the last Unit for 10 seconds\n\
            artifact_prefix='a/'; Test unit written to a/timeout-cd34\n\
            SUMMARY: libFuzzer: timeout\n";
        let described = log_finding_describe(log, REPLAY, ExitStatus::from_raw(70 << 8));
        assert_eq!(described, format!("libFuzzer: timeout; input a/timeout-cd34, replay {REPLAY} a/timeout-cd34"));
        let silent = log_finding_describe("", REPLAY, ExitStatus::from_raw(1 << 8));
        assert_eq!(silent, "cargo fuzz run exited with exit status: 1");
    }

    /// Judges a run that ended with `log` by a replay that `script` stands in for.
    fn replayed(name: &str, log: &str, script: &str) -> Result<String, String> {
        let directory = std::env::temp_dir().join(format!("nya-xtask-{name}-{}", std::process::id()));
        for part in ["logs", "inputs/lex"] {
            fs::create_dir_all(directory.join(part)).expect("the scratch directory is made");
        }
        fs::write(directory.join("logs/lex.log"), log).expect("the log is written");
        let mut command = Command::new("sh");
        command.args(["-c", script, "sh"]);
        let outcome = timeout_replay(
            PartReplay { command, target: "lex", part: "lex", directory: &directory },
            "found".to_owned(),
        );
        fs::remove_dir_all(&directory).expect("the scratch directory is removed");
        outcome
    }

    const TIMEOUT_LOG: &str = "Test unit written to a/timeout-cd34\nSUMMARY: libFuzzer: timeout\n";

    #[test]
    fn an_input_past_its_limit_that_ends_alone_is_no_failure() {
        let script = "[ \"$1 $3\" = 'a/timeout-cd34 -timeout=30' ] && echo \"Executed $1 in 4012 ms\"";
        let line = replayed("alone-ends", TIMEOUT_LOG, script).expect("the input ends");
        assert!(line.starts_with("input a/timeout-cd34 ran past 10 s beside the other runs and takes 4.0 s"), "{line}");
    }

    #[test]
    fn an_input_past_its_limit_that_hangs_alone_stays_a_failure() {
        let script = "echo 'SUMMARY: libFuzzer: timeout'; exit 70";
        let message = replayed("alone-hangs", TIMEOUT_LOG, script).expect_err("a hang");
        assert!(message.starts_with("found; alone: libFuzzer: timeout"), "{message}");
        let silent = replayed("alone-silent", TIMEOUT_LOG, "exit 0").expect_err("an input that did not run");
        assert!(silent.starts_with("found; alone it did not run"), "{silent}");
    }

    #[test]
    fn an_input_as_slow_alone_stays_a_failure() {
        for milliseconds in [10_000, 25_000] {
            let script = format!("echo \"Executed $1 in {milliseconds} ms\"");
            let message = replayed("alone-slow", TIMEOUT_LOG, &script).expect_err("the limit holds alone too");
            assert!(message.starts_with("found; input a/timeout-cd34 ran past 10 s beside the other"), "{message}");
            assert!(message.contains(&format!("takes {}.0 s alone", milliseconds / 1000)), "{message}");
        }
        assert!(replayed("alone-fast", TIMEOUT_LOG, "echo \"Executed $1 in 9999 ms\"").is_ok(), "below the limit");
    }

    /// libFuzzer writes a slow input before it goes on, under a name of its own.
    #[test]
    fn the_input_that_hangs_is_replayed_and_not_a_slow_one_before_it() {
        let log = format!("artifact_prefix='a/'; Test unit written to a/slow-unit-ab12\n{TIMEOUT_LOG}");
        let script = "[ \"$1\" = a/slow-unit-ab12 ] && echo \"Executed $1 in 4012 ms\" && exit 0; exit 70";
        replayed("slow-first", &log, script).expect_err("the hang is found");
        assert_eq!(log_input(&log), Some("a/timeout-cd34"));
        let slow = "Test unit written to a/slow-unit-ab12\nSUMMARY: libFuzzer: timeout\n";
        assert_eq!(log_timeout_input(slow), None);
    }

    #[test]
    fn a_replay_of_many_inputs_has_an_end() {
        assert_eq!(replay_seconds_max(1), 90);
        assert_eq!(replay_seconds_max(4096), REPLAY_SECONDS_MAX);
    }

    /// The seconds each run of a part got, its lines and its failures, where the first `stops` runs end at an input
    /// that is slow beside the others alone.
    fn stopped_part_fuzz(name: &str, stops: usize) -> (Vec<u64>, String, Vec<String>) {
        let directory = std::env::temp_dir().join(format!("nya-xtask-{name}-{}", std::process::id()));
        fs::create_dir_all(directory.join("logs")).expect("the scratch directory is made");
        let wrapper = wrapper("lex", &[]);
        let seconds = std::cell::RefCell::new(Vec::new());
        let part_start = |fuzzed: &FuzzedPart<'_>| {
            let is_stopped = seconds.borrow().len() < stops;
            seconds.borrow_mut().push(fuzzed.seconds);
            let log_path = directory.join("logs/lex.log");
            let (log, script) = if is_stopped {
                (TIMEOUT_LOG, "sleep 1.2; exit 70")
            } else {
                ("Done 7 runs in 1 second(s)\n", "exit 0")
            };
            fs::write(&log_path, log).expect("the log is written");
            let child = Command::new("sh").args(["-c", script]).spawn().expect("the shell starts");
            let inputs = directory.join("inputs/lex");
            Ok(PartRun {
                part: "lex".to_owned(),
                child,
                started: Instant::now(),
                log_path,
                replay: REPLAY.to_owned(),
                inputs,
            })
        };
        let replay_command = |_: &Wrapper| {
            let mut command = Command::new("sh");
            command.args(["-c", "echo \"Executed $1 in 4012 ms\"", "sh"]);
            command
        };
        let mut failures = Failures::default();
        let parts = vec![FuzzedPart { wrapper: &wrapper, part: TargetPart::whole("lex"), seconds: 3, restarts: 0 }];
        let runner = PartRunner { directory: &directory, part_start, replay_command };
        let summaries = parts_fuzz(parts, &runner, &mut failures);
        fs::remove_dir_all(&directory).expect("the scratch directory is removed");
        (seconds.into_inner(), summaries, failures.lines)
    }

    #[test]
    fn a_part_that_a_slow_input_stopped_fuzzes_on_for_the_time_left() {
        let (seconds, summaries, failures) = stopped_part_fuzz("fuzzed-on", 1);
        assert_eq!(seconds, [3, 2]);
        assert!(summaries.contains("takes 4.0 s alone"), "{summaries}");
        assert!(summaries.contains("7 runs in 1 second(s)"), "{summaries}");
        assert_eq!(failures, [""; 0]);
    }

    #[test]
    fn a_part_that_slow_inputs_stop_every_time_fails() {
        let (seconds, _, failures) = stopped_part_fuzz("stopped-always", usize::MAX);
        assert_eq!(seconds, [3, 2, 1, 1]);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("stopped so after 3 more starts too"), "{failures:?}");
    }

    #[test]
    fn a_failure_that_is_no_timeout_is_not_replayed() {
        let log = "Test unit written to a/crash-ab12\nSUMMARY: libFuzzer: deadly signal\n";
        let script = "echo 'Executed a/crash-ab12 in 1 ms'";
        assert_eq!(replayed("no-timeout", log, script), Err("found".to_owned()));
    }
}
