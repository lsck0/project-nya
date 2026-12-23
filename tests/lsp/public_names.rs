//! The index of public names, R-438, over a simulated directory: what a request reads, what stands while a file is
//! unread, and what a change does.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use frontend::completion::OutsideScope;
use harness::sim::{Faults, Platform, Seed};
use lsp::public_names::PublicNames;

const PROJECT: &str = "/project";

fn path(name: &str) -> PathBuf {
    Path::new(PROJECT).join(name)
}

fn file(name: &str) -> String {
    format!("scope a;\n\npub const {name} := 1;\n\nconst hidden := 2;\n")
}

fn platform_with(files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (name, declared) in files {
        platform.files.write(&path(name), file(declared).as_bytes()).expect("the file writes");
    }
    platform
}

/// The names of the index, by path.
fn names(index: &PublicNames) -> Vec<String> {
    let scopes = index.scopes(&[Path::new(PROJECT)]);
    scopes.iter().flat_map(|scope| scope.names.iter().map(|named| named.name.clone())).collect()
}

#[test]
fn a_request_reads_until_its_bytes_are_spent_and_the_next_one_goes_on() {
    let platform = platform_with(&[("a.nl", "first"), ("b.nl", "second"), ("inner/c.nl", "third")]);
    let index = PublicNames::default();
    index.directory_list(platform.files.as_ref(), Path::new(PROJECT));
    assert!(!index.files_read(platform.files.as_ref(), OutsideScope::read, 1), "one file is more than a byte");
    assert_eq!(names(&index), ["first"], "a private name is in no index");
    assert!(index.files_read(platform.files.as_ref(), OutsideScope::read, usize::MAX));
    assert_eq!(names(&index), ["first", "second", "third"]);
}

#[test]
fn a_changed_file_keeps_its_names_until_it_is_read_and_a_removed_one_goes() {
    let platform = platform_with(&[("a.nl", "first"), ("b.nl", "second")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directory_list(files, Path::new(PROJECT));
    index.files_read(files, OutsideScope::read, usize::MAX);
    files.write(&path("a.nl"), file("renamed").as_bytes()).expect("the file writes");
    files.write(&path("c.nl"), file("added").as_bytes()).expect("the file writes");
    files.remove_file(&path("b.nl")).expect("the file is removed");
    index.files_changed(&BTreeSet::from(["a.nl", "b.nl", "c.nl"].map(path)));
    assert_eq!(names(&index), ["first", "second"]);

    let read = RefCell::new(Vec::new());
    let scope_read = |path: &Path, text: Vec<u8>| {
        read.borrow_mut().push(path.to_path_buf());
        OutsideScope::read(path, text)
    };
    assert!(index.files_read(files, scope_read, usize::MAX));
    assert_eq!(names(&index), ["renamed", "added"]);
    assert_eq!(read.into_inner(), [path("a.nl"), path("c.nl")], "what did not change is not read again");
}

#[test]
fn a_change_where_no_listing_goes_adds_no_file() {
    let platform = platform_with(&[("a.nl", "first")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directory_list(files, Path::new(PROJECT));
    let changed = ["out/b.nl", "vendor/c.nl", ".hidden/d.nl", "e.txt", "inner/f.nl"];
    for name in changed {
        files.write(&path(name), file("added").as_bytes()).expect("the file writes");
    }
    index.files_changed(&BTreeSet::from(changed.map(path)));
    assert_eq!(index.paths(&[Path::new(PROJECT)]), ["a.nl", "inner/f.nl"].map(path));
}

#[test]
fn a_file_that_changes_while_it_is_read_is_read_again() {
    let platform = platform_with(&[("a.nl", "first")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directory_list(files, Path::new(PROJECT));
    let change_during = |path: &Path, text: Vec<u8>| {
        files.write(path, file("later").as_bytes()).expect("the file writes");
        index.files_changed(&BTreeSet::from([path.to_path_buf()]));
        OutsideScope::read(path, text)
    };
    index.files_read(files, change_during, usize::MAX);
    assert_eq!(names(&index), ["first"]);
    index.files_read(files, OutsideScope::read, usize::MAX);
    assert_eq!(names(&index), ["later"]);
}

#[test]
fn a_closed_index_reads_no_more() {
    let platform = platform_with(&[("a.nl", "first")]);
    let index = PublicNames::default();
    index.directory_list(platform.files.as_ref(), Path::new(PROJECT));
    index.close();
    assert!(!index.files_read(platform.files.as_ref(), OutsideScope::read, usize::MAX));
    assert!(names(&index).is_empty());
}
