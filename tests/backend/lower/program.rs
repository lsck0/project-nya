//! A program's modules: which file's holds the entry, which functions each holds, and where their trap sites stand.

use std::path::{Path, PathBuf};

use backend::ir::module_verify;
use backend::lower::{function_hash, program_lower};
use frontend::loader::{self, Layout};
use harness::jobs::SimulatedExecutor;
use harness::sim::{Faults, Platform, Seed};

const ROOT_PATH: &str = "/project/main.nl";
const ROOT: &str = "scope main;

const shapes := scope \"shapes\";

const main := fn() {
    const inner := fn() {
        let side := shapes.side(1);
    };
    inner();
};
";
const SHAPES: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    return length + 1;
};

const main := fn() {};
";
const LIMITS: &str = "scope limits;\n\npub const LIMIT := 1;\n\nconst _ := fn() {};\n\nconst _ := fn() {};\n\n\
    const _ := fn() { const h := fn() -> s32 { return 3; }; };\n\n\
    const _ := fn() { const h := fn() -> s32 { return 3; }; };\n";

#[test]
fn the_root_s_own_main_is_the_entry_and_a_file_without_a_function_has_no_module() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let root = ROOT.replacen("\n\n", "\n\nconst limits := scope \"limits\";\n", 1);
    let files = [(ROOT_PATH, root.as_str()), ("/project/shapes.nl", SHAPES), ("/project/limits.nl", LIMITS)];
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    for name in ["core", "io", "meta"] {
        let text = Platform::real().files.read(&Path::new("std").join(format!("{name}.nl"))).expect("std reads");
        let path = Path::new("/toolchain/std").join(format!("{name}.nl"));
        platform.files.write(&path, &text).expect("the simulated file system writes");
    }
    let layout = Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") };
    let mut loaded = loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(ROOT_PATH));
    loaded.database.code_hasher_install(function_hash);
    let modules = program_lower(&loaded, Path::new(ROOT_PATH), |path| path.to_string_lossy().into_owned());
    let mut entries = Vec::new();
    for module in &modules {
        assert_eq!(module_verify(module), Ok(()), "{}", module.name);
        assert_ne!(module.name, "limits", "constants and functions nothing can name lower to nothing");
        let entry = module.entry.map(|entry| module.symbols.text(module.functions[entry as usize].symbol));
        entries.extend(entry.map(|symbol| (module.name.clone(), symbol)));
    }
    assert_eq!(entries, [("main".to_owned(), "main.main() -> void".to_owned())]);
    let shapes = modules.iter().find(|module| module.name == "shapes").expect("shapes lowers");
    let sites: Vec<_> = shapes.functions.iter().flat_map(|function| &function.sites).collect();
    assert_eq!(sites.len(), 1, "the addition's overflow check");
    assert_eq!((sites[0].line, sites[0].column), (4, 19), "R-121: the `+` in its file");
}
