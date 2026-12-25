use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use frontend::diagnostic::{Code, Diagnostic, FileId, Span};
use frontend::laws::{FrontendState, label_outside};
use frontend::loader::{Layout, Library, load};
use fuzz::checkout::SHADER_COMPILER;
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

#[test]
fn a_label_outside_its_file_is_named() {
    let diagnostic = Diagnostic::error(Code::EnvironmentFailed, "a message".to_owned())
        .with_primary(Span::new(FileId(0), 4, 9), "a label");
    assert_eq!(label_outside(&diagnostic, 0, Some(9)), None);
    let outside = label_outside(&diagnostic, 0, Some(8)).expect("the label ends past the file");
    assert!(outside.ends_with("at 4..9 of 8 bytes"), "{outside}");
    let unknown = label_outside(&diagnostic, 0, None).expect("the label is of no file");
    assert!(unknown.ends_with("at 4..9 of no file"), "{unknown}");
}
