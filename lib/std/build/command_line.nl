//! The line of a build program, `nya build release`, read into a struct as `std/cli` reads a program's own, R-008.
//!
//! ```nya
//! const .{ build, cli } := scope "std";
//! const command_line := scope "std/build/command_line";
//!
//! const Kind := enum u8 {
//!     debug;
//!     release;
//! };
//!
//! const Words := struct {
//!     #cli.Positional
//!     kind: Kind = .debug;
//! };
//!
//! const main := fn(builder: *mut build.Builder) {
//!     switch command_line.parse(builder, Words).kind {
//!         case .debug: { build.settings(builder, .{ mode = .some(.debug) }); };
//!         case .release: { build.settings(builder, .{ mode = .some(.release) }); };
//!     }
//! };
//! ```
scope command_line;

const build := scope "std/build";
const cli := scope "std/cli";

/// The words and flags the line gives `builder`'s program. One that `T` has no place for ends the build with a usage
/// error that lists what `T` takes.
pub const parse := fn(builder: *mut build.Builder, T: type) -> T {
    // The debug form of an enum value is `.name`.
    let command := f"{builder.command:?}"[1..];
    let form := cli.form(T, command, "");
    switch form.read(T, build.words_take(builder)) {
        case .value(words): { return words; };
        case .error(.usage(usage)): { build.usage_fail(f"{usage.message}\n{form.help()}"); };
    }
};
