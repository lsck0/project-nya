//! What is being built, R-197 and R-232, and the program that says so, `build.nl`, R-008 and R-260.
//!
//! `build.mode` and `build.target` are ordinary constants, so `if build.target.os == .windows { }` is an ordinary `if`:
//! both sides are checked, and the side that cannot run is not in the executable.
//!
//! ```nya
//! const .{ build, cli } := scope "std";
//! const command_line := scope "std/build/command_line";
//! const time := scope "std/time";
//!
//! const Kind := enum u8 {
//!     debug;
//!     nightly;
//! };
//!
//! const Words := struct {
//!     #cli.Positional
//!     kind: Kind = .debug;
//! };
//!
//! const main := fn(builder: *mut build.Builder) {
//!     switch command_line.parse(builder, Words).kind {
//!         case .debug: {};
//!         case .nightly: {
//!             build.settings(builder, .{ mode = .some(.release) });
//!             build.fuzz(builder, .{ duration = .some(time.seconds(3600)) });
//!         };
//!     }
//!     let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
//!     build.grant(builder, "src/game", .{ "std/file" });
//!     for message in build.messages(builder, game) {
//!         if let .linked(artifact) := message {
//!             build.copy_file(builder, artifact.path, "dist/game");
//!         }
//!     }
//! };
//! ```
//!
//! What a word after the path means, `nya build release`, says the program: `std/build/command_line` reads them into a
//! struct. `std/build/default` is the program of a project without one.
scope build;

const arena := scope "std/arena";
const cpu := scope "std/cpu";
const iter := scope "std/iter";
const meta := scope "std/meta";
const paths := scope "std/path";
const serde := scope "std/serde";
const text := scope "std/text";
const time := scope "std/time";

/// R-134.
@intrinsic("build.Mode")
pub const Mode := enum u8 {
    debug;
    dev;
    release;
    test;
    bench;
    fuzz;
    coverage;
    profile;
};

pub const Arch := enum u8 {
    x86_64;
    aarch64;
    riscv64;
    wasm64;
};

pub const Os := enum u8 {
    linux;
    windows;
    android;
    /// No system below the program.
    none;
    web;
};

@intrinsic("build.Target")
pub const Target := struct {
    arch: Arch;
    os: Os;
    /// The features every processor the build runs on has. `cpu.has` asks the one it runs on.
    features: Slice(*cpu.Feature);
};

/// A target as `-target x86_64-linux` names it.
pub const Pair := struct {
    arch: Arch;
    os: Os;
};

/// Every pair of R-012.
pub const TARGETS: Pair[_] = .{
    .{ arch = .x86_64, os = .linux },
    .{ arch = .aarch64, os = .linux },
    .{ arch = .riscv64, os = .linux },
    .{ arch = .x86_64, os = .none },
    .{ arch = .aarch64, os = .none },
    .{ arch = .riscv64, os = .none },
    .{ arch = .aarch64, os = .android },
    .{ arch = .x86_64, os = .android },
    .{ arch = .riscv64, os = .android },
    .{ arch = .x86_64, os = .windows },
    .{ arch = .aarch64, os = .windows },
    .{ arch = .wasm64, os = .web },
};

/// The target of a pair, with the features every processor of its architecture has.
@intrinsic("build.target_of") const target_of: fn(pair: Pair) -> Target;

@intrinsic("build.mode") pub const mode: Mode;
@intrinsic("build.target") pub const target: Target;

/// What a compile time program may know of its build, R-079. It has no clock and no entropy of its own.
pub const Metadata := struct {
    /// From `SOURCE_DATE_EPOCH`.
    timestamp: time.Instant;
    /// Derived from the build, so that a build reproduces bit for bit.
    seed: u64;
};

@intrinsic("build.metadata") pub const metadata: Metadata;

// The metaprogram `build.nl`, R-008 and R-260. It has no effect of its own: everything below is added to the `Builder`,
// which `nya build` reads once `main` returned, or at the message it was added at, R-078.

pub const Checks := enum u8 {
    on;
    /// Removes the kinds of R-121 that may go. `debug`, `test` and `fuzz` builds ignore it.
    off;
};

pub const LibraryKind := enum u8 {
    /// `out/bin/libtour.so` or `tour.dll`, whose exports are the `@c_export` functions, R-233.
    shared;
};

pub const Web := struct {
    /// Without them the module links without shared memory, for a host that cannot send the two headers, R-285.
    threads: b8 = true;
};

/// Where a `none` executable lies in memory, R-181.
pub const Layout := struct {
    /// The stable symbol of the entry, `kernel.start() -> noreturn`, R-025.
    entry: String;
    stack_size: u64;
    sections: Slice(*Section);
};

pub const Section := struct {
    name: String;
    address: u64;
    alignment: u64;
};

/// What an executable or a library is made of, R-008.
pub const Options := struct {
    name: String;
    /// The file with `main`, `src/main.nl`.
    root: String;
    /// Of a library alone.
    kind: ?LibraryKind = .none;
    checks: Checks = .on;
    /// The modules that run without checks while the others keep theirs, R-240.
    checks_off: Slice(*String) = .{};
    /// The modules in which no operator may allocate, R-193.
    allocations_forbidden: Slice(*String) = .{};
    c_sources: Slice(*String) = .{};
    c_archives: Slice(*String) = .{};
    /// Has to be there for a `none` executable and for no other.
    layout: ?Layout = .none;
    /// How often a scope may be added at or after `.checked`, R-067. Without it none may.
    round_limit: ?u32 = .none;
    /// How many freed bytes a build that checks memory keeps poisoned before it hands them out again, R-318.
    quarantine_bytes: u64 = 1 << 30;
    web: Web = .{};
} requires name != "" and root != "" and (round_limit is .none or round_limit != .some(0));

/// One of the build's executables or libraries, as `add_executable` and `add_library` give it.
pub const Executable := struct {
    index: u64;
};

/// What a vendored package's code must be granted by the root `build.nl`, R-307.
pub const Request := enum u8 {
    /// To start a process.
    run;
    /// To write outside `out/`.
    write;
    /// To run its macros as native code, R-274.
    native_macros;
};

/// One thing to carry out after `main` returned, in the order they were added.
pub const Action := union {
    write: struct {
        path: String;
        contents: String;
    };
    copy: struct {
        from: String;
        to: String;
    };
    run: Slice(*String);
    c_header: struct {
        executable: Executable;
        path: String;
    };
};

/// What the build program runs for, R-440.
pub const Command := enum u8 {
    build;
    run;
    watch;
    /// Every command that builds nothing too, `nya format` and the language server among them, so that all of them read
    /// the same settings.
    check;
    test;
    fuzz;
    bench;
    debug;
};

pub const Optimization := enum u8 {
    /// `-O0`.
    off;
    /// `-O1`.
    basic;
    /// `-O2`.
    full;
};

/// How the program is built. A field left out keeps what the mode or the line says.
pub const Settings := struct {
    /// Without it the command's own: `.test`, `.fuzz` and `.bench` under those commands and `.debug` under the others.
    mode: ?Mode = .none;
    /// Where the line has no `-target`. Without either it is the host's.
    target: ?Pair = .none;
    /// In place of the mode's own, R-134.
    optimization: ?Optimization = .none;
    /// Whether ThinLTO links the program, in place of the mode's own.
    link_time: ?b8 = .none;
};

pub const Warnings := enum u8 {
    reported;
    /// `nya check` exits 1 over one. No warning stops a build, R-144.
    failed;
};

pub const Check := struct {
    warnings: Warnings = .reported;
    /// The pairs `nya check` checks beside the build's own, `build.TARGETS` for every one, unless the line has a
    /// `-target`. The language server checks the build's own alone, R-081.
    targets: Slice(*Pair) = .{};
};

pub const Selection := enum u8 {
    every;
    /// Those whose call graph reaches what changed since the last run in this `out/`.
    affected;
};

/// How `nya test` runs the tests its line selects, R-009.
pub const Test := struct {
    selection: Selection = .every;
    /// In place of every `cases` and `sim.seeds(n)`.
    seeds: ?u32 = .none;
    /// How long each test may take, in place of its own `timeout` and of the usual minute.
    timeout: ?time.Duration = .none;
    /// Processes at once, one for each processor when left out.
    jobs: ?u32 = .none;
    /// Runs them in the interpreter's reference mode, R-335.
    is_reference: b8 = false;
    /// Tests the tests with mutations of the code, R-323.
    has_mutants: b8 = false;
} requires seeds != .some(0) and jobs != .some(0) and (timeout is .none or timeout > .some(time.nanoseconds(0)));

/// When `nya fuzz` stops without a finding, R-166. Without a limit it runs until it is interrupted, and on a terminal
/// alone.
pub const Fuzz := struct {
    duration: ?time.Duration = .none;
    runs: ?u64 = .none;
} requires (duration is .none or runs is .none);

pub const Watch := struct {
    /// Reruns the affected tests after each patch.
    has_tests: b8 = false;
};

/// The two settings of the formatter, R-004. Its style has none.
pub const Format := struct {
    /// How wide a line may be.
    columns: u32 = 120;
    /// The files and directories it leaves alone, by their paths in the project.
    skipped: Slice(*String) = .{};
} requires columns > 0;

pub const Bench := struct {
    /// The relative rise of a median, past the last one and its spread, at which `nya bench` fails, R-167.
    threshold: f64 = 0.05;
} requires threshold > 0.0;

/// The modules through which effects reach a program, R-130, with the tables of the context each stands for. The last
/// three are the engine's, each with everything under its path.
pub const PLATFORMS: (String, Slice(*String))[_] = .{
    ("std/file", .{ "files" }),
    ("std/net", .{ "network" }),
    ("std/clock", .{ "clock" }),
    ("std/entropy", .{ "entropy" }),
    ("std/thread", .{ "threads" }),
    ("std/process", .{ "processes" }),
    ("std/terminal", .{ "input", "output" }),
    ("std/jit", .{}),
    ("std/mmio", .{}),
    ("std/web", .{}),
    ("engine/window", .{}),
    ("engine/audio", .{}),
    ("engine/gpu", .{}),
};

pub const is_platform := fn(module: String) -> b8 {
    return PLATFORMS |> iter.any(fn[module](known) stands_for(known.0, module));
};

/// Whether a platform module's name in a grant stands for `module`: a device of the engine is a directory of scopes.
pub const stands_for := fn(platform: String, module: String) -> b8 {
    return platform == module or (text.starts_with(platform, "engine/") and paths.contains(platform, module));
};

/// What the modules under a path may reach.
pub const Grant := struct {
    module: String;
    names: Slice(*String);
    /// Where `build.nl` writes them.
    names_span: meta.Span;
    site: meta.Location;
};

const RequestGrant := struct {
    package: String;
    requests: Slice(*Request);
    site: meta.Location;
};

const Requested := struct {
    action: Action;
    /// The vendored package whose code asked, empty for the project's own.
    package: String;
    site: meta.Location;
};

const AddedScope := struct {
    path: String;
    scope_added: meta.Scope;
    site: meta.Location;
};

/// What `main` stated, in the order it did. `nya` reads it, and no other module can write it.
@opaque
@intrinsic("build.Plan")
pub const Plan := struct {
    executables: Options[];
    libraries_optional: String[];
    grants: Grant[];
    is_all_granted: b8 = false;
    request_grants: RequestGrant[];
    requested: Requested[];
    scopes: AddedScope[];
    diagnostics: meta.Diagnostic[];
    glibc: ?String = .none;
    settings: Settings = .{};
    check: Check = .{};
    test: Test = .{};
    fuzz: Fuzz = .{};
    watch: Watch = .{};
    format: Format = .{};
    bench: ?Bench = .none;
    /// Set by `words_take`: words nobody read are a usage error.
    is_line_read: b8 = false;
    /// Set by the first `messages`, which reads the options and the grants.
    is_frozen: b8 = false;
};

/// What `main` of a `build.nl` takes, R-008.
pub const Builder := struct {
    command: Command;
    /// The last segment of the project directory's absolute path.
    project: String;
    /// What the line gives the program: all after the command but the path, `nya`'s own flags and what follows `--`.
    words: Slice(*String);
    /// Of the program that is built, as `settings` left them. `build.mode` and `build.target` are those of `build.nl`
    /// itself, R-197.
    mode: Mode;
    target: Target;
    /// Whether the line has a `-target`, which goes before the one `settings` states.
    is_target_given: b8;
    plan: *mut Plan;
};

/// The root of a `build.nl` calls it for `main`'s argument.
pub const Builder.create := fn(
    command: Command,
    project: String,
    words: Slice(*String),
    mode_built: Mode,
    target_built: Target,
    is_target_given: b8,
) -> Builder {
    let memory := meta.arena();
    let plan := kept(
        memory.push(
            Plan.{
                executables = .create(memory),
                libraries_optional = .create(memory),
                grants = .create(memory),
                request_grants = .create(memory),
                requested = .create(memory),
                scopes = .create(memory),
                diagnostics = .create(memory),
            },
        ),
    );
    return .{ command, project, words, mode = mode_built, target = target_built, is_target_given, plan };
};

const FROZEN := "options and grants are stated before the first `build.messages`, which reads them, R-260";
const LAYOUT := "a `none` executable, and no other, states its `layout`, R-181";
const ROOT_ALONE := "the root `build.nl` alone states this, not a vendored package, R-307";

/// The vendored package whose code called into this scope, by its path under `vendor/`, empty for the project's own.
/// Read from the call stack and not from an argument, which the package could make up.
@intrinsic("build.caller_package") const caller_package: fn() -> String;

/// The words of the line, for `std/build/command_line` or a parser of the program's own. Words that no program reads
/// are a usage error of `nya`, so that none is lost without a word.
pub const words_take := fn(builder: *mut Builder) -> Slice(*String) {
    builder.plan.is_line_read = true;
    return builder.words;
};

/// Ends the build program over a line it does not understand: a usage error of `nya`, exit 2, R-337.
@intrinsic("build.usage_fail") pub const usage_fail: fn(message: String) -> noreturn;

/// How the program is built. A second call replaces the fields it states and keeps the others.
pub const settings := fn(builder: *mut Builder, stated: Settings)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    let settings := &mut builder.plan.settings;
    if let .some(chosen) := stated.mode {
        settings.mode = .some(chosen);
        builder.mode = chosen;
    }
    if let .some(pair) := stated.target {
        settings.target = .some(pair);
    }
    if stated.optimization is .some(_) {
        settings.optimization = stated.optimization;
    }
    if stated.link_time is .some(_) {
        settings.link_time = stated.link_time;
    }
    if let .some(pair) := stated.target and not builder.is_target_given {
        builder.target = target_of(pair);
    }
};

/// A second call adds to the first: a warning fails the check where one of them says so, and `targets` replaces the
/// pairs of the first unless it is empty.
pub const check := fn(builder: *mut Builder, options: Check)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    let check := &mut builder.plan.check;
    if options.warnings == .failed {
        check.warnings = .failed;
    }
    if options.targets.count > 0 {
        check.targets = stored(options.targets);
    }
};

/// A second call adds to the first, so what the line asks for, `nya test affected`, and what the program states stand
/// together in either order: a number or a duration left out keeps the first one's.
pub const test := fn(builder: *mut Builder, options: Test)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    let test := &mut builder.plan.test;
    if options.selection == .affected {
        test.selection = .affected;
    }
    if options.seeds is .some(_) {
        test.seeds = options.seeds;
    }
    if options.timeout is .some(_) {
        test.timeout = options.timeout;
    }
    if options.jobs is .some(_) {
        test.jobs = options.jobs;
    }
    test.is_reference = test.is_reference or options.is_reference;
    test.has_mutants = test.has_mutants or options.has_mutants;
};

pub const fuzz := fn(builder: *mut Builder, options: Fuzz)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    builder.plan.fuzz = options;
};

pub const watch := fn(builder: *mut Builder, options: Watch)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    builder.plan.watch = options;
};

pub const format := fn(builder: *mut Builder, options: Format)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    builder.plan.format = stored(options);
};

pub const add_executable := fn(builder: *mut Builder, options: Options) -> Executable
requires meta.require(not builder.plan.is_frozen, FROZEN)
    and meta.require(options.kind is .none, "`kind` is an option of `build.add_library`")
    and meta.require((options.layout is .some(_)) == (builder.target.os == .none), LAYOUT)
{
    return executable_add(builder, options);
};

pub const add_library := fn(builder: *mut Builder, options: Options) -> Executable
requires meta.require(not builder.plan.is_frozen, FROZEN)
    and meta.require(options.kind is .some(_), "a library says its `kind`, `.shared`, R-233")
{
    return executable_add(builder, options);
};

const executable_add := fn(builder: *mut Builder, options: Options) -> Executable {
    let executables := &mut builder.plan.executables;
    for known in executables.items {
        if known.name == options.name {
            meta.trap(.assert, f"two of the build's executables are named `{options.name}`");
        }
    }
    _ = kept(executables.push(stored(options)));
    return .{ index = executables.items.count - 1 };
};

/// Loads the library at run time where the machine has it, R-233.
pub const link_optional := fn(builder: *mut Builder, options: struct { name: String; })
requires meta.require(not builder.plan.is_frozen, FROZEN)
{
    _ = kept(builder.plan.libraries_optional.push(stored(options.name)));
};

/// The oldest glibc a dynamic Linux executable runs on, `"2.31"`, R-011. Without a call it is that of the oldest
/// distribution nya supports.
pub const glibc_floor := fn(builder: *mut Builder, version: String)
requires meta.require(not builder.plan.is_frozen, FROZEN)
{
    builder.plan.glibc = .some(stored(version));
};

pub const bench := fn(builder: *mut Builder, options: Bench)
requires meta.require(not builder.plan.is_frozen, FROZEN)
{
    builder.plan.bench = .some(options);
};

/// Lets the modules under `module` reach platform modules, `"std/file"`, and C libraries, `"c/sdl"`, R-130. `.{}` makes
/// them pure. `module` is a path of the project or a package's git import path, R-132, and the longest one that covers
/// a module counts. `std/check` holds the program to it.
pub const grant := fn(
    builder: *mut Builder,
    module: String,
    $names: Slice(*String),
    site: meta.Location = meta.caller(),
)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    for name in names {
        if not is_platform(*name) and not text.starts_with(*name, "c/") {
            meta.fail_at_value(*name, f"`{*name}` needs no grant: one names a platform module or `c/<library>`");
        }
    }
    let names_span := meta.written_span(names);
    _ = kept(builder.plan.grants.push(.{ module = stored(module), names, names_span, site }));
};

/// Grants the project's own modules, all outside `vendor/`, what a single file is granted: every platform module and
/// every C library, R-132. A `grant` of a longer path still counts before it.
pub const grant_all := fn(builder: *mut Builder)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    builder.plan.is_all_granted = true;
};

/// Lets the code of a vendored package ask for `requests`, `build.grant_requests(builder, "github.com/someone/engine",
/// .{ .run })`, R-307.
pub const grant_requests := fn(
    builder: *mut Builder,
    package: String,
    requests: Slice(*Request),
    site: meta.Location = meta.caller(),
)
requires meta.require(not builder.plan.is_frozen, FROZEN) and meta.require(caller_package() == "", ROOT_ALONE)
{
    _ = kept(builder.plan.request_grants.push(.{ package = stored(package), requests = stored(requests), site }));
};

/// Starts the program with its arguments after `main` returned, and never in the language server.
pub const request_run := fn(builder: *mut Builder, command: Slice(*String), site: meta.Location = meta.caller())
requires command.count > 0
{
    action_add(builder, .run(command), .some(.run), site);
};

/// Writes `value` as `.ns` text, R-408, after `main` returned.
pub const write_data := fn(builder: *mut Builder, path: String, value: $T, site: meta.Location = meta.caller())
requires T: serde.Serializable
{
    let mut contents := text.Buffer.create(meta.arena());
    if serde.ns_write(&mut contents, value) is .error(failure) {
        meta.trap(.assert, f"`{path}` cannot be written: {failure}");
    }
    let written: Action = .write(.{ path, contents = contents.view() });
    action_add(builder, written, request_of(path), site);
};

/// Copies a file of the build, `out/bin/game` to `dist/game`, after `main` returned.
pub const copy_file := fn(builder: *mut Builder, from: String, to: String, site: meta.Location = meta.caller()) {
    action_add(builder, .copy(.{ from, to }), request_of(to), site);
};

/// The C header of every `@c_export` function of `executable` and of its types, R-227.
pub const c_header := fn(
    builder: *mut Builder,
    executable: Executable,
    path: String,
    site: meta.Location = meta.caller(),
) {
    action_add(builder, .c_header(.{ executable, path }), request_of(path), site);
};

/// What writing to `path` asks for: nothing under `out/`. A path that climbs back out of it is not under it.
const request_of := fn(path: String) -> ?Request {
    let plain := kept(paths.normalize(meta.arena(), path));
    return if paths.contains("out", plain) { .none } else { .some(.write) };
};

/// A request a vendored package makes without the grant for it fails here, at its call. What the build reads as source
/// or through `file.embed` no action may write, which `nya` checks against the files it read, R-105.
const action_add := fn(builder: *mut Builder, action: Action, needed: ?Request, site: meta.Location) {
    let package := caller_package();
    if package != "" and let .some(request) := needed {
        let mut is_granted := false;
        for granted in builder.plan.request_grants.items {
            if granted.package == package {
                for known in granted.requests {
                    is_granted = is_granted or *known == request;
                }
            }
        }
        if not is_granted {
            meta.trap(
                .assert,
                f"the package `{package}` asks for `{request:?}`: allow it in the root `build.nl` with \
                    `build.grant_requests(builder, \"{package}\", .{{ {request:?} })`",
            );
        }
    }
    _ = kept(builder.plan.requested.push(.{ action = stored(action), package, site }));
};

/// A finding of the build itself. An error fails the build, R-245.
pub const report := fn(builder: *mut Builder, diagnostic: meta.Diagnostic) {
    _ = kept(builder.plan.diagnostics.push(diagnostic));
};

/// Adds a scope that the program imports by `path`, R-260: one `meta.scope_make` made or a `scope { ... }` written in
/// `build.nl`. Its declarations come as messages of their own, and at `.checked` or later it starts a round.
///
/// A path that names a file or a directory of the project, of `vendor/`, of the library or of the bindings is refused
/// by `nya`, and so is a scope with a tag whose `meta.tagged` was read in an earlier round, R-175.
pub const add_scope := fn(
    builder: *mut Builder,
    path: String,
    scope_added: meta.Scope,
    site: meta.Location = meta.caller(),
) {
    for known in builder.plan.scopes.items {
        if known.path == path {
            let before := f"{known.site.file}:{known.site.line}:{known.site.column}";
            meta.trap(.assert, f"a scope is added at `{path}` twice, first at {before}");
        }
    }
    _ = kept(builder.plan.scopes.push(.{ path = stored(path), scope_added, site }));
};

/// A copy with everything it points to: the build reads it after `main` returned, when a caller's array is gone.
const stored := fn(value: $T) -> T {
    return kept(meta.clone_deep(&value, meta.arena()));
};

const kept := fn(result: Result($T, arena.OutOfMemory)) -> T {
    let .value(value) := result else {
        meta.trap(.out_of_memory, "no memory is left for what a build states");
    };
    return value;
};

// What `std/check` reads of it.

/// The plan of the program that is checked, `.none` for a single file, which has no `build.nl`.
@intrinsic("build.plan") const plan_of: fn(program: *meta.Program) -> ?*Plan;

/// The options of the executable that is checked.
@intrinsic("build.executable") const executable_of: fn(program: *meta.Program) -> ?Executable;

/// The grants of the program, `.none` for a single file, which is granted everything, R-132.
pub const grants := fn(program: *meta.Program) -> ?Slice(*Grant) {
    return .some(plan_of(program)?.grants.items);
};

/// The modules of the executable in which nothing may allocate, R-193.
pub const allocations_forbidden := fn(program: *meta.Program) -> Slice(*String) {
    let .some(plan) := plan_of(program) else {
        return .{};
    };
    let .some(executable) := executable_of(program) else {
        return .{};
    };
    return plan.executables.items[executable.index].allocations_forbidden;
};

// The messages of a build, R-260.

/// One step of an executable's compilation. Each one a loop subscribed to comes once, in an order the source alone
/// fixes: the files as the imports lead to them, the declarations by file and place, `.checked`, `.linked` if there was
/// no error, `.complete`. A round that a scope started brings the files that waited for it, and a `.checked` again.
@intrinsic("build.Message")
pub const Message := union {
    file: File;
    declaration: meta.Declaration;
    diagnostic: meta.Diagnostic;
    /// Everything that waits for no scope is typed.
    checked;
    /// The executable stands, and an error a loop reports now still fails the build.
    linked: Artifact;
    /// The last one.
    complete: Outcome;
};

pub const File := struct {
    path: String;
    /// All of it, so that a finding about the file stands at its first byte.
    span: meta.Span;
};

pub const Artifact := struct {
    path: String;
    size: u64;
    /// The xxh3-128 of its bytes.
    hash: u128;
};

pub const Outcome := struct {
    success: b8;
    errors: u64;
    warnings: u64;
};

pub const MessageKind := meta.Variant(Message);

/// What a loop hears, and all it depends on: a change that touches no message of these kinds does not run it again.
pub const Subscription := struct {
    kinds: Slice(*MessageKind) = .{ .file, .checked, .linked, .complete };
    /// Where it is not empty, `.declaration` comes for what carries one of these tags alone.
    tags: Slice(*type) = .{};
};

pub const Messages := struct {
    builder: *mut Builder;
    executable: Executable;
    subscription: Subscription;
};

/// `for message in build.messages(builder, game) { switch message { ... } }`. Options and grants are fixed from here
/// on.
pub const messages := fn(builder: *mut Builder, executable: Executable, subscription: Subscription = .{}) -> Messages {
    builder.plan.is_frozen = true;
    return .{ builder, executable, subscription };
};

/// Waits for the next message, and is `.none` after `.complete`. What the last one's handler added is read here.
@intrinsic("build.messages.next", .{ effect = true })
pub const Messages.next: fn(messages: *mut Messages) -> ?Message;
