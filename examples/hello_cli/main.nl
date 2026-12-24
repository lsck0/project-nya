//! Greets by name: `hello_cli -name nya` says "hello, nya". `hello_cli -help` lists the flags, from the struct below.
scope main;

const cli := scope "std/cli";
const file := scope "std/file";
const io := scope "std/io";
const text := scope "std/text";

/// Read when the program is compiled, so the executable needs no file beside it. The path starts at this file, and a
/// banner that is not UTF-8 is an error of the build.
const BANNER := text.from_utf8(file.embed("../../assets/logos/nya.txt"))!;

/// The command line. Each field is a flag, its default is what it holds when the flag is left out, and its comment is
/// its line in the help.
const Options := struct {
    /// Whom to greet.
    name: String = "world";
};

const main := fn() {
    // A flag the program does not have ends it here, with a message and exit code 64.
    let options := cli.parse(Options);
    io.print(BANNER);
    io.println(f"hello, {options.name}");
};
