//! `completion.rs` over a loaded program: half written text around the place, what comes first, the scopes a program
//! does not hold, and the call around a place, R-438, R-439.

use std::path::Path;
use std::sync::Arc;

use frontend::completion::{Completion, Outside, OutsideScope, Rank, call_help, complete, name_fixes};
use frontend::loader::Loaded;

use crate::query::program;

const MAIN: &str = "/project/main.nl";
const SHAPES: &str = "scope shapes;

pub const area := fn(side: u64) -> u64 {
    return side;
};
";

/// The program of a text whose place is marked `|`, and the place.
fn loaded(marked: &str) -> (Loaded, u32) {
    let offset = marked.find('|').expect("the place is marked") as u32;
    let text = marked.replace('|', "");
    (program(&[(MAIN, &text), ("/project/shapes.nl", SHAPES)]), offset)
}

fn completed(marked: &str, outside: &[Arc<OutsideScope>]) -> Completion {
    let (loaded, offset) = loaded(marked);
    let file = loaded.database.file(Path::new(MAIN)).expect("the root is loaded");
    let paths_list = || outside.iter().map(|scope| scope.path.clone()).collect();
    let outside = Outside { paths_list: &paths_list, scopes_read: &|| outside.to_vec() };
    complete(&loaded.database, file, offset, outside)
}

fn first_labels(found: &Completion) -> Vec<&str> {
    let wanted = found.items.iter().filter(|item| item.rank == Rank::WantedType);
    wanted.map(|item| item.label.as_str()).collect()
}

#[test]
fn a_half_written_statement_still_knows_its_type_and_locals() {
    let called = "const take := fn(small: u8, large: u64) -> u64 {\n    return large;\n};\n";
    let function = |written: &str| {
        format!("scope main;\n\n{called}\nconst give := fn(small: u8, large: u64) -> u64 {{\n    {written}\n}};\n")
    };
    for (written, wanted) in [
        ("return |;", ["large", "take", "give"]),
        ("return |", ["large", "take", "give"]),
        ("return la|", ["large", "take", "give"]),
        ("return take(small, |", ["large", "take", "give"]),
        ("return take(small, |);", ["large", "take", "give"]),
        ("let next: u64 = |\n    return large;", ["large", "take", "give"]),
        ("let next := take(small, |\n    let other := (;", ["large", "take", "give"]),
    ] {
        assert_eq!(first_labels(&completed(&function(written), &[])), wanted, "{written:?}");
    }
    let byte = completed(&function("return take(|"), &[]);
    assert_eq!(first_labels(&byte), ["small"], "the first parameter wants a byte");
}

#[test]
fn a_scope_the_program_does_not_hold_is_offered_with_its_import() {
    let shapes = Arc::new(OutsideScope::read(Path::new("/project/shapes.nl"), SHAPES.as_bytes().to_vec()));
    let found =
        completed("scope main;\n\nconst f := fn() -> u64 {\n    return ar|\n};\n", std::slice::from_ref(&shapes));
    let area = found.items.iter().find(|item| item.label == "area").expect("the public name is offered");
    assert_eq!((area.text.as_str(), area.scope.as_deref()), ("shapes.area", Some("shapes")));
    assert_eq!(area.import.as_ref().map(|import| import.name.as_str()), Some("shapes"));

    let (loaded, _) = loaded("scope main;\n\nconst f := fn() -> u64 {\n    return area(1);\n};\n|");
    let file = loaded.database.file(Path::new(MAIN)).expect("the root is loaded");
    let fixes = name_fixes(&loaded.database, file, "area", &[shapes]);
    assert_eq!(fixes.iter().map(|fix| fix.text.as_str()).collect::<Vec<&str>>(), ["shapes.area"]);
}

#[test]
fn a_call_is_found_from_the_tokens_before_the_place() {
    let help = |written: &str| {
        let source = format!(
            "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst add := fn(left: u64, right: u64) -> u64 {{\n    \
             {written}\n}};\n"
        );
        let (loaded, offset) = loaded(&source);
        let file = loaded.database.file(Path::new(MAIN)).expect("the root is loaded");
        let found = call_help(&loaded.database, file, offset)?;
        Some((found.signatures[found.active].label(), found.parameter))
    };
    let add = |parameter: Option<usize>| Some(("add(left: u64, right: u64) -> u64".to_owned(), parameter));
    for (written, expected) in [
        ("return add(|", add(Some(0))),
        ("return add(left, |", add(Some(1))),
        ("return add((left), right|);", add(Some(1))),
        ("return add(right = |", add(Some(1))),
        ("return add(left, right, |", add(None)),
        ("return add(shapes.area(|", Some(("area(side: u64) -> u64".to_owned(), Some(0)))),
        ("return add(shapes.area(1), |", add(Some(1))),
        ("return add(left, right)|;", None),
        ("return missing(|", None),
        ("|return left;", None),
    ] {
        assert_eq!(help(written), expected, "{written:?}");
    }
}
