//! The build program of a project without a `build.nl`, R-440. Copied to a project's root as `build.nl`, with its scope
//! line changed to `scope build;`, it builds the same, so it is where a build program of one's own starts.
scope default;

const build := scope "std/build";
const cli := scope "std/cli";
const command_line := scope "std/build/command_line";
const time := scope "std/time";

/// The kinds of build, `nya build release`.
const Kind := enum u8 {
    /// Quick to build, with every check and what the debugger needs.
    debug;
    /// Optimized lightly, to run while working on it.
    dev;
    /// What is shipped. `nya check release` fails on a warning.
    release;
    /// As `release`, measured: writes a trace and a flame graph to `out/profile/`.
    profile;
};

const Words := struct {
    #cli.Positional
    kind: ?Kind = .none;
};

const WatchWord := enum u8 {
    debug;
    dev;
    release;
    profile;
    /// Reruns the affected tests after each patch.
    test;
};

const WatchWords := struct {
    #cli.Positional
    words: Slice(*WatchWord) = .{};
};

const TestWord := enum u8 {
    debug;
    dev;
    release;
    profile;
    /// Counts the lines the tests run.
    coverage;
    /// Runs the tests that reach what changed since the last run.
    affected;
    /// Runs them in the interpreter's reference mode.
    reference;
    /// Tests the tests with mutations of the code.
    mutants;
};

const TestWords := struct {
    #cli.Positional
    words: Slice(*TestWord) = .{};
};

pub const main := fn(builder: *mut build.Builder) {
    line_read(builder);
    build.format(builder, .{ columns = 120, skipped = .{} });
    build.fuzz(builder, .{ duration = .some(time.seconds(60)) });
    build.add_executable(builder, .{ name = builder.project, root = "src/main.nl" });
    build.grant_all(builder);
};

/// Gives the words of the line the meaning they have without a `build.nl`, for a build program that adds none.
pub const line_read := fn(builder: *mut build.Builder) {
    switch builder.command {
        case .watch: { watch_read(builder); };
        case .test: { test_read(builder); };
        case _: { kind_read(builder); };
    }
};

const kind_read := fn(builder: *mut build.Builder) {
    let .some(kind) := command_line.parse(builder, Words).kind else {
        return;
    };
    switch kind {
        case .debug: { build.settings(builder, .{ mode = .some(.debug) }); };
        case .dev: { build.settings(builder, .{ mode = .some(.dev) }); };
        case .release: {
            build.settings(builder, .{ mode = .some(.release) });
            build.check(builder, .{ warnings = .failed });
        };
        case .profile: { build.settings(builder, .{ mode = .some(.profile) }); };
    }
};

const watch_read := fn(builder: *mut build.Builder) {
    let mut mode: ?build.Mode = .none;
    for word in command_line.parse(builder, WatchWords).words {
        switch *word {
            case .debug: { mode = mode_set_once(mode, .debug); };
            case .dev: { mode = mode_set_once(mode, .dev); };
            case .release: { mode = mode_set_once(mode, .release); };
            case .profile: { mode = mode_set_once(mode, .profile); };
            case .test: { build.watch(builder, .{ has_tests = true }); };
        }
    }
    build.settings(builder, .{ mode });
};

const test_read := fn(builder: *mut build.Builder) {
    let mut mode: ?build.Mode = .none;
    let mut options: build.Test = .{};
    for word in command_line.parse(builder, TestWords).words {
        switch *word {
            case .debug: { mode = mode_set_once(mode, .debug); };
            case .dev: { mode = mode_set_once(mode, .dev); };
            case .release: { mode = mode_set_once(mode, .release); };
            case .profile: { mode = mode_set_once(mode, .profile); };
            case .coverage: { mode = mode_set_once(mode, .coverage); };
            case .affected: { options.selection = .affected; };
            case .reference: { options.is_reference = true; };
            case .mutants: { options.has_mutants = true; };
        }
    }
    build.settings(builder, .{ mode });
    build.test(builder, options);
};

/// `mode`, the one kind the line names so far.
const mode_set_once := fn(before: ?build.Mode, mode: build.Mode) -> ?build.Mode {
    if before is .some(_) {
        build.usage_fail("a line names one kind of build");
    }
    return .some(mode);
};
