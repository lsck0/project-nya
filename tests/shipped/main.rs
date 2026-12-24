//! The shipped C libraries, R-403 and R-404: each program of this directory, `<name>.nl`, is built with `$NYA_BIN` and
//! run, and prints what `<name>.expected` holds. A library whose archive `cargo xtask archives` has not built fails its
//! program, never skips it. The examples that open a window are built and started too: `examples/hello_sdl` and
//! `examples/triangle` on SDL's offscreen driver, `examples/hello_raylib` only to its clean end without a display.
//! Spawning `nya` makes the target full tier.

use std::path::{Path, PathBuf};

use harness::sim::{Platform, ProcessCommand, ProcessOutput};

const PROGRAMS_DIRECTORY: &str = "tests/shipped";
const TRIANGLE_PATH: &str = "examples/triangle/main.nl";
const WINDOW_DIRECTORY: &str = "tests/shipped/window";

/// How long `hello_sdl` and the triangle draw until they are told to quit.
const DRAWING_SECONDS: &str = "2";

fn run(platform: &Platform, program: PathBuf, arguments: &[&str]) -> ProcessOutput {
    run_with(platform, program, arguments, Vec::new())
}

fn run_with(
    platform: &Platform,
    program: PathBuf,
    arguments: &[&str],
    environment: Vec<(String, String)>,
) -> ProcessOutput {
    let arguments = arguments.iter().map(|argument| (*argument).to_owned()).collect();
    let command = ProcessCommand { program, arguments, directory: None, environment };
    platform.processes.run(&command).expect("the process starts")
}

fn variable(platform: &Platform, name: &str) -> String {
    platform.environment.variable(name).unwrap_or_else(|| panic!("the environment has {name}"))
}

/// Builds `examples/<name>` in a project that has the asset at the same place, since a file embeds only what its
/// project holds, R-105: the executable.
fn example_build(platform: &Platform, name: &str, asset: &str) -> PathBuf {
    let project = Path::new("target/shipped/examples").join(name);
    let root = format!("examples/{name}/main.nl");
    for path in [root.as_str(), asset] {
        let bytes = platform.files.read(Path::new(path)).unwrap_or_else(|error| panic!("{path} reads: {error}"));
        platform.files.write(&project.join(path), &bytes).expect("it is copied");
    }
    let build = format!(
        "scope build;\n\nconst build := scope \"std/build\";\n\nconst main := fn(builder: *mut build.Builder) {{\n    \
         build.add_executable(builder, .{{ name = \"{name}\", root = \"{root}\" }});\n    \
         build.grant_all(builder);\n}};\n"
    );
    platform.files.write(&project.join("build.nl"), build.as_bytes()).expect("build.nl writes");
    let built = run(platform, PathBuf::from(variable(platform, "NYA_BIN")), &["build", &project.to_string_lossy()]);
    assert_eq!(built.code, Some(0), "nya build {name}: {}", String::from_utf8_lossy(&built.stderr));
    project.join("out/bin").join(name)
}

/// Builds `source` as `directory/main.nl` and returns its executable.
fn program_build(platform: &Platform, name: &str, directory: &Path, source: &[u8]) -> PathBuf {
    let nya = platform.environment.variable("NYA_BIN").expect("NYA_BIN names the nya executable cargo xtask ci builds");
    let path = directory.join("main.nl");
    platform.files.write(&path, source).expect("the program writes");
    let built = run(platform, PathBuf::from(&nya), &["build", &path.to_string_lossy()]);
    assert_eq!(built.code, Some(0), "nya build {name}: {}", String::from_utf8_lossy(&built.stderr));
    directory.join("out/bin/main")
}

/// Builds every program into `target/shipped/<test>/<name>/` and hands `check` its name and its executable.
fn programs_each(test: &str, check: impl Fn(&Platform, &str, &Path)) {
    let platform = Platform::real();
    let mut paths = platform.files.read_dir(Path::new(PROGRAMS_DIRECTORY)).expect("the programs are listed");
    paths.retain(|path| path.extension().is_some_and(|extension| extension == "nl"));
    assert!(!paths.is_empty(), "{PROGRAMS_DIRECTORY} holds programs");
    for path in paths {
        let name = path.file_stem().and_then(|name| name.to_str()).expect("a program's name is UTF-8");
        let directory = Path::new("target/shipped").join(test).join(name);
        let source = platform.files.read(&path).expect("the program reads");
        check(&platform, name, &program_build(&platform, name, &directory, &source));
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
            "raylib" => &[
                "raylib: raylib, with raymath",
                "raylib: GLFW, Zlib",
                "raylib: miniaudio, MIT-0",
                "raylib: glad, ",
                "raylib: OpenSimplex noise, ",
            ],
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

/// Whether the executable holds these bytes anywhere, the names of its symbols among them.
fn executable_holds(platform: &Platform, executable: &Path, searched: &[u8]) -> bool {
    let program = platform.files.read(executable).expect("the executable reads");
    program.windows(searched.len()).any(|window| window == searched)
}

/// Whether the executable holds the asset's bytes, as `file.embed` puts them there.
fn asset_is_inside(platform: &Platform, executable: &Path, asset: &str) -> bool {
    let asset = platform.files.read(Path::new(asset)).expect("the asset reads");
    executable_holds(platform, executable, &asset)
}

fn environment_of(variables: &[(&str, &str)]) -> Vec<(String, String)> {
    variables.iter().map(|&(name, value)| (name.to_owned(), value.to_owned())).collect()
}

/// `examples/hello_raylib` started where no display is, so it opens no window on the desktop: raylib says that it has
/// none, and the program ends with 1. No test draws its frame, since raylib needs a display and the devenv has none.
#[test]
fn r403_hello_raylib_holds_its_font_and_ends_with_an_error_without_a_display() {
    const FONT: &str = "assets/fonts/IBMPlexMono.ttf";
    let platform = Platform::real();
    let executable = example_build(&platform, "hello_raylib", FONT);
    assert!(asset_is_inside(&platform, &executable, FONT), "the font's bytes are in the executable");

    let environment = environment_of(&[("DISPLAY", "no-display"), ("WAYLAND_DISPLAY", "no-display")]);
    let ran = run_with(&platform, executable, &[], environment);
    let said = String::from_utf8_lossy(&ran.stdout);
    assert_eq!(ran.code, Some(1), "it ends by itself, with an error: {said}");
    assert!(said.contains("Failed to initialize platform"), "raylib says why: {said}");
}

/// A program over `scope "sdl"` declares nothing of C itself: the binding's types and functions reach SDL as they stand.
#[test]
fn a_window_opens_through_the_binding_of_sdl() {
    let platform = Platform::real();
    let path = Path::new(WINDOW_DIRECTORY).join("main.nl");
    let source = platform.files.read(&path).expect("the program reads");
    let executable = program_build(&platform, "window", Path::new("target/shipped/window"), &source);
    let expected = platform.files.read(&path.with_extension("expected")).expect("the program has its output");
    let offscreen = environment_of(&[("SDL_VIDEO_DRIVER", "offscreen")]);
    let ran = run_with(&platform, executable, &[], offscreen);
    let printed = String::from_utf8_lossy(&ran.stdout);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!((ran.code, printed), (Some(0), String::from_utf8_lossy(&expected)), "{said}");
}

/// The window of `examples/hello_sdl` on SDL's offscreen driver and Mesa's software device, under Vulkan's validation
/// layer: it draws until the interrupt, which SDL hands it as the closing of the window, then frees all it made. What
/// its shaders draw is not read back here.
#[test]
fn r093_hello_sdl_draws_its_shaders_until_it_is_told_to_quit() {
    const ICON: &str = "assets/icons/nyangine.png";
    let platform = Platform::real();
    let executable = example_build(&platform, "hello_sdl", ICON);
    assert!(asset_is_inside(&platform, &executable, ICON), "the icon's bytes are in the executable");

    let program = executable.to_string_lossy();
    let environment = environment_of(&[
        ("LC_ALL", "C"),
        ("SDL_VIDEO_DRIVER", "offscreen"),
        ("SDL_VULKAN_LIBRARY", &variable(&platform, "NYA_VULKAN_LOADER")),
        ("VK_DRIVER_FILES", &variable(&platform, "NYA_VULKAN_DRIVER")),
        ("VK_LAYER_PATH", &variable(&platform, "NYA_VULKAN_LAYERS")),
        ("VK_INSTANCE_LAYERS", "VK_LAYER_KHRONOS_validation"),
    ]);
    // `--verbose` prints a line for each signal sent, so a program that ends before the interrupt leaves none, and one
    // that does not end at it a second.
    let arguments = ["--verbose", "--preserve-status", "--signal=INT", "--kill-after=60", DRAWING_SECONDS, &program];
    let ran = run_with(&platform, PathBuf::from("timeout"), &arguments, environment);
    assert_eq!(ran.code, Some(0), "it ends well: {}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "", "it prints nothing");
    let interrupted = format!("timeout: sending signal INT to command '{program}'\n");
    assert_eq!(String::from_utf8_lossy(&ran.stderr), interrupted, "it ran until the interrupt, without an error");

    let environment = environment_of(&[("SDL_VIDEO_DRIVER", "no-driver")]);
    let failed = run_with(&platform, executable, &[], environment);
    assert_eq!(failed.code, Some(1), "without a video driver it ends with an error");
    assert!(!failed.stderr.is_empty(), "and says why");
}

#[test]
fn r403_a_library_only_a_function_main_never_reaches_calls_costs_nothing() {
    let platform = Platform::real();
    let source = |call: &str| {
        format!(
            "scope main;\n\n@c_import(.{{ library = \"sdl\" }})\nconst SDL_GetVersion: fn() -> s32;\n\n\
             const version := fn() -> s32 {{\n    return SDL_GetVersion();\n}};\n\n\
             const main := fn() {{\n    {call}\n}};\n"
        )
    };
    for (name, call, is_linked) in [("reached", "let held := version();", true), ("unreached", "", false)] {
        let directory = Path::new("target/shipped/r403_unreached").join(name);
        let executable = program_build(&platform, name, &directory, source(call).as_bytes());
        assert_eq!(run(&platform, executable.clone(), &[]).code, Some(0), "{name} runs");
        assert_eq!(executable_holds(&platform, &executable, b"SDL_GetVersion"), is_linked, "{name}");
        let notices = executable.with_file_name("main.licenses.txt");
        assert_eq!(platform.files.exists(&notices), is_linked, "{name}: the notices");
    }
}

/// `examples/triangle` drawing as `hello_sdl` does, until the interrupt. What its shaders draw is
/// `tests/backend/triangle.rs`'s.
#[test]
fn the_triangle_example_draws_without_an_error_until_it_is_told_to_quit() {
    let platform = Platform::real();
    let source = platform.files.read(Path::new(TRIANGLE_PATH)).expect("the example reads");
    let executable = program_build(&platform, "triangle", Path::new("target/shipped/triangle"), &source);
    let environment = environment_of(&[
        ("SDL_VIDEO_DRIVER", "offscreen"),
        ("SDL_VULKAN_LIBRARY", &variable(&platform, "NYA_VULKAN_LOADER")),
        ("VK_DRIVER_FILES", &variable(&platform, "NYA_VULKAN_DRIVER")),
        ("VK_LAYER_PATH", &variable(&platform, "NYA_VULKAN_LAYERS")),
        ("VK_INSTANCE_LAYERS", "VK_LAYER_KHRONOS_validation"),
    ]);
    let program = executable.to_string_lossy();
    let arguments = ["--preserve-status", "--signal=INT", "--kill-after=60", DRAWING_SECONDS, &program];
    let ran = run_with(&platform, PathBuf::from("timeout"), &arguments, environment);
    let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert_eq!((ran.code, said.as_str()), (Some(0), ""), "it ends well, and prints nothing, which one that fails does");
}
