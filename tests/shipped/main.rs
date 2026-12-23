//! The shipped C libraries, R-403 and R-404: each program of this directory, `<name>.nl`, is built with `$NYA_BIN` and
//! run, and prints what `<name>.expected` holds. A library whose archive `cargo xtask archives` has not built fails its
//! program, never skips it. Spawning `nya` makes the target full tier.

use std::path::{Path, PathBuf};

use harness::sim::{Platform, ProcessCommand, ProcessOutput};

const PROGRAMS_DIRECTORY: &str = "tests/shipped";

fn run(platform: &Platform, program: PathBuf, arguments: &[&str]) -> ProcessOutput {
    let arguments = arguments.iter().map(|argument| (*argument).to_owned()).collect();
    let command = ProcessCommand { program, arguments, directory: None, environment: Vec::new() };
    platform.processes.run(&command).expect("the process starts")
}

/// Builds every program into `target/shipped/<test>/<name>/` and hands `check` its name and its executable.
fn programs_each(test: &str, check: impl Fn(&Platform, &str, &Path)) {
    let platform = Platform::real();
    let nya = platform.environment.variable("NYA_BIN").expect("NYA_BIN names the nya executable cargo xtask ci builds");
    let mut paths = platform.files.read_dir(Path::new(PROGRAMS_DIRECTORY)).expect("the programs are listed");
    paths.retain(|path| path.extension().is_some_and(|extension| extension == "nl"));
    assert!(!paths.is_empty(), "{PROGRAMS_DIRECTORY} holds programs");
    for path in paths {
        let name = path.file_stem().and_then(|name| name.to_str()).expect("a program's name is UTF-8");
        let directory = Path::new("target/shipped").join(test).join(name);
        let copy = directory.join("main.nl");
        platform.files.write(&copy, &platform.files.read(&path).expect("the program reads")).expect("it is copied");
        let built = run(&platform, PathBuf::from(&nya), &["build", &copy.to_string_lossy()]);
        assert_eq!(built.code, Some(0), "nya build {name}: {}", String::from_utf8_lossy(&built.stderr));
        check(&platform, name, &directory.join("out/bin/main"));
    }
}

#[test]
fn r403_every_program_of_a_shipped_library_builds_and_prints_what_it_expects() {
    programs_each("r403", |platform, name, executable| {
        let expected = Path::new(PROGRAMS_DIRECTORY).join(format!("{name}.expected"));
        let expected = platform.files.read(&expected).expect("each program has its expected output");
        let output = run(platform, executable.to_path_buf(), &[]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.code, Some(0), "{name}: {stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&expected), "{name}: {stderr}");
    });
}

#[test]
fn r404_the_notices_of_what_a_program_links_stand_beside_it() {
    programs_each("r404", |platform, name, executable| {
        let notices = platform.files.read(&executable.with_file_name("main.licenses.txt"));
        let notices = String::from_utf8(notices.expect("the notices are written")).expect("they are UTF-8");
        let parts: &[&str] = match name {
            "sdl" => {
                &["sdl: SDL, Zlib", "sdl: xsettings-client, HPND-sell-variant", "RED HAT DISCLAIMS ALL WARRANTIES"]
            }
            "sqlite" => &["sqlcipher: ", "sqlean: ", "sqlite_vec: ", "tomcrypt: ", "tommath: "],
            _ => panic!("{name} names no notice it expects"),
        };
        for part in parts {
            assert!(notices.contains(part), "{name}: no `{part}` in {notices}");
        }
    });
}
