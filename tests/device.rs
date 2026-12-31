//! Shaders on Mesa's software Vulkan device through SDL's GPU API, shared by `tests/backend/` and `tests/shaders.rs`
//! through `#[path]`. SDL is the devenv's, the version whose sources `vendor/sdl/` pins, R-403, R-406.

use std::path::{Path, PathBuf};

use harness::sim::{Platform, ProcessCommand};

const RUNNER_SOURCE: &str = "tests/backend/codegen_spirv/run.c";

fn exported(name: &str) -> String {
    Platform::real().environment.variable(name).unwrap_or_else(|| panic!("the devenv exports {name}"))
}

/// Builds `run.c` as `program` against the devenv's SDL.
pub fn runner_build(platform: &Platform, program: &Path) -> PathBuf {
    let sdl = exported("NYA_SDL3");
    let (include, library) = sdl.split_once(':').expect("NYA_SDL3 names two directories");
    platform.files.write(&program.with_extension("txt"), sdl.as_bytes()).expect("the directory is made");
    let runpath = format!("-Wl,-rpath,{library}");
    let output = program.to_string_lossy();
    let vulkan_include = exported("NYA_VULKAN_HEADERS");
    let compile = ["-std=c23", "-Wall", "-Werror", "-O1", "-I", include, "-I", &vulkan_include, RUNNER_SOURCE];
    let link = ["-L", library, &runpath, "-lSDL3", "-o", &output];
    let arguments = compile.iter().chain(&link).map(|word| (*word).to_owned()).collect();
    let command = ProcessCommand {
        program: PathBuf::from(fuzz::differential::CLANG),
        arguments,
        directory: None,
        environment: Vec::new(),
    };
    let built = platform.processes.run(&command).expect("clang runs");
    assert_eq!(built.code, Some(0), "{}", String::from_utf8_lossy(&built.stderr));
    program.to_path_buf()
}

/// Runs shaders through SDL's GPU API on Mesa's software device, with no window and Vulkan's validation layer on;
/// what the runner writes to `output`. A warning is no failure: SDL's own barriers over a volume give one.
pub fn device_run(
    platform: &Platform,
    program: &Path,
    arguments: Vec<String>,
    output: &Path,
) -> Result<Vec<u8>, String> {
    let variables = [
        ("SDL_VIDEO_DRIVER", "offscreen".to_owned()),
        ("SDL_VULKAN_LIBRARY", exported("NYA_VULKAN_LOADER")),
        ("VK_DRIVER_FILES", exported("NYA_VULKAN_DRIVER")),
        ("VK_LAYER_PATH", exported("NYA_VULKAN_LAYERS")),
    ];
    let environment = variables.map(|(name, value)| (name.to_owned(), value)).to_vec();
    let command = ProcessCommand { program: program.to_path_buf(), arguments, directory: None, environment };
    let ran = platform.processes.run(&command).expect("the runner runs");
    let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    if ran.code != Some(0) || said.contains("VUID") || said.contains("Validation Error") {
        return Err(format!("the device's run ended with {:?}: {said}", ran.code));
    }
    platform.files.read(output).map_err(|error| error.to_string())
}
