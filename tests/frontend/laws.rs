use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use frontend::database::SourceText;
use frontend::laws::FrontendState;
use frontend::loader::{Layout, Library, load};
use fuzz::checkout::{SHADER_COMPILER, std_write};
use harness::invariant::Invariants;
use harness::jobs::ThreadExecutor;
use harness::sim::{Faults, Platform, Seed};

/// Trees read past an eviction are named with the cap: the load leaves one for its one thread, and each file read
/// after it adds one until the next.
#[test]
fn trees_held_past_the_cap_break_their_law() {
    let platform = Platform::simulated(Seed(1), Faults::NONE);
    let imports: String = (0..5).map(|index| format!("const part_{index} := scope \"part_{index}\";\n")).collect();
    let write = |path: String, text: String| platform.files.write(Path::new(&path), text.as_bytes());
    write("/project/main.nl".to_owned(), format!("scope main;\n{imports}")).expect("the simulated file system writes");
    for index in 0..5 {
        write(format!("/project/part_{index}.nl"), format!("scope part_{index};\nconst value := {index};\n"))
            .expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded = load(&platform, &ThreadExecutor::new(1), layout, Path::new("/project/main.nl"), SHADER_COMPILER);
    let files: Vec<_> = loaded.files.iter().map(|loaded_file| loaded_file.file).collect();
    let laws_check = |files: &[_]| {
        let state = FrontendState {
            database: &loaded.database,
            files,
            trees_before: loaded.database.trees_cap(),
            instances: &[],
        };
        let invariants = Invariants::new(Seed(1), 1);
        catch_unwind(AssertUnwindSafe(|| invariants.laws_check("test.read", &state, FrontendState::LAWS)))
    };
    assert!(laws_check(&files[..1]).is_ok(), "the load leaves the cap's trees");
    for &file in &files {
        loaded.database.syntax_tree(file, |tree| assert!(tree.tokens.count() > 0, "the file has tokens"));
    }
    let payload = laws_check(&files[..1]).expect_err("the files read hold their trees");
    let message = payload.downcast_ref::<String>().expect("the panic has a message");
    assert!(message.contains("frontend.trees_held_within_the_cap"), "{message}");
    assert!(message.contains("1 kept and 1 read"), "{message}");
}

/// A law reads how many types there are after the body it holds to that count: one that no change kept is checked by
/// the law itself, which adds the types only it names.
#[test]
fn a_body_that_a_law_checks_first_holds_no_type_past_the_pool() {
    let platform = Platform::simulated(Seed(1), Faults::NONE);
    std_write(platform.files.as_ref(), Path::new("/toolchain/std"));
    let main = PathBuf::from("/project/main.nl");
    let text = |held: &str| {
        let hold = format!("const hold := fn(value: $T) {{\n    let mut held: {held};\n}};\n");
        format!("scope main;\n\n{hold}\nconst main := fn() {{\n    hold(true);\n}};\n")
    };
    platform.files.write(&main, text("T = value").as_bytes()).expect("the simulated file system writes");
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut loaded = load(&platform, &ThreadExecutor::new(1), layout, &main, SHADER_COMPILER);
    let instances = loaded.database.program_instances();
    assert_eq!(instances.reached.len(), 1, "the program reaches one instance of `hold`");
    loaded
        .database
        .apply_edit(std::slice::from_ref(&main), vec![SourceText::read(text("?*T[7] = .none").into_bytes())]);
    let state =
        FrontendState { database: &loaded.database, files: &[], trees_before: 0, instances: &instances.reached };
    Invariants::new(Seed(1), 1).laws_check("test.edited", &state, FrontendState::LAWS);
}
