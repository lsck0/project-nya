//! The index of public names, R-438, over a simulated directory: what a request reads, what stands while a file is
//! unread, and what a change does.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use frontend::completion::OutsideScope;
use frontend::project::Projects;
use harness::sim::{Faults, FileSystem, Platform, Seed};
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

/// Projects beside a toolchain without a folder.
fn projects(files: &dyn FileSystem) -> Projects<'_> {
    Projects::new(files, Path::new("/toolchain/lib"))
}

fn scope_read(path: &Path, text: Vec<u8>) -> Option<OutsideScope> {
    Some(OutsideScope::read(path, text))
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
    index.directories_list(projects(platform.files.as_ref()), &[Path::new(PROJECT)]);
    assert!(!index.files_read(platform.files.as_ref(), scope_read, 1), "one file is more than a byte");
    assert_eq!(names(&index), ["first"], "a private name is in no index");
    assert!(index.files_read(platform.files.as_ref(), scope_read, usize::MAX));
    assert_eq!(names(&index), ["first", "second", "third"]);
}

/// A file whose memory the machine refuses is no empty one: the next request reads it, and this one goes on.
#[test]
fn a_file_refused_its_memory_is_read_by_the_next_request() {
    let platform = platform_with(&[("a.nl", "first"), ("b.nl", "second")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directories_list(projects(files), &[Path::new(PROJECT)]);
    let first_refused = |read: &Path, text: Vec<u8>| if read == path("a.nl") { None } else { scope_read(read, text) };
    assert!(index.files_read(files, first_refused, usize::MAX));
    assert_eq!(names(&index), ["second"]);
    assert!(index.files_read(files, scope_read, usize::MAX));
    assert_eq!(names(&index), ["first", "second"]);
}

#[test]
fn a_changed_file_keeps_its_names_until_it_is_read_and_a_removed_one_goes() {
    let platform = platform_with(&[("a.nl", "first"), ("b.nl", "second")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directories_list(projects(files), &[Path::new(PROJECT)]);
    index.files_read(files, scope_read, usize::MAX);
    files.write(&path("a.nl"), file("renamed").as_bytes()).expect("the file writes");
    files.write(&path("c.nl"), file("added").as_bytes()).expect("the file writes");
    files.remove_file(&path("b.nl")).expect("the file is removed");
    index.files_changed(&BTreeSet::from(["a.nl", "b.nl", "c.nl"].map(path)));
    assert_eq!(names(&index), ["first", "second"]);

    let read = RefCell::new(Vec::new());
    let scope_noted = |path: &Path, text: Vec<u8>| {
        read.borrow_mut().push(path.to_path_buf());
        scope_read(path, text)
    };
    assert!(index.files_read(files, scope_noted, usize::MAX));
    assert_eq!(names(&index), ["renamed", "added"]);
    assert_eq!(read.into_inner(), [path("a.nl"), path("c.nl")], "what did not change is not read again");
}

#[test]
fn a_change_where_no_listing_goes_adds_no_file() {
    let platform = platform_with(&[("a.nl", "first")]);
    let files = platform.files.as_ref();
    let index = PublicNames::default();
    index.directories_list(projects(files), &[Path::new(PROJECT)]);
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
    index.directories_list(projects(files), &[Path::new(PROJECT)]);
    let change_during = |path: &Path, text: Vec<u8>| {
        files.write(path, file("later").as_bytes()).expect("the file writes");
        index.files_changed(&BTreeSet::from([path.to_path_buf()]));
        scope_read(path, text)
    };
    index.files_read(files, change_during, usize::MAX);
    assert_eq!(names(&index), ["first"]);
    index.files_read(files, scope_read, usize::MAX);
    assert_eq!(names(&index), ["later"]);
}

#[test]
fn a_closed_index_reads_no_more() {
    let platform = platform_with(&[("a.nl", "first")]);
    let index = PublicNames::default();
    index.directories_list(projects(platform.files.as_ref()), &[Path::new(PROJECT)]);
    index.close();
    assert!(!index.files_read(platform.files.as_ref(), scope_read, usize::MAX));
    assert!(names(&index).is_empty());
}

/// This repository, opened as a project, holds the toolchain's `std/`: its files stand in the index once, and are read
/// after the project's own.
#[test]
fn a_file_of_two_directories_is_read_once_and_with_the_later() {
    let platform = platform_with(&[("std/a.nl", "shipped"), ("z.nl", "own")]);
    let index = PublicNames::default();
    let directories = [Path::new(PROJECT), &path("std")];
    index.directories_list(projects(platform.files.as_ref()), &directories);
    let read = RefCell::new(Vec::new());
    let scope_noted = |path: &Path, text: Vec<u8>| {
        read.borrow_mut().push(path.to_path_buf());
        scope_read(path, text)
    };
    assert!(index.files_read(platform.files.as_ref(), scope_noted, usize::MAX));
    assert_eq!(read.into_inner(), [path("z.nl"), path("std/a.nl")]);
    assert_eq!(index.scopes(&directories).len(), 2);
}

/// A file as large as a binding's, whose names take their time to read, is no addition to what a request read already.
#[test]
fn a_file_past_a_requests_bytes_waits_for_the_next() {
    let platform = platform_with(&[("a.nl", "first"), ("b.nl", "second")]);
    let large = format!("{}{}", file("second"), "// more\n".repeat(100));
    platform.files.write(&path("b.nl"), large.as_bytes()).expect("the file writes");
    let index = PublicNames::default();
    index.directories_list(projects(platform.files.as_ref()), &[Path::new(PROJECT)]);
    assert!(!index.files_read(platform.files.as_ref(), scope_read, 100));
    assert_eq!(names(&index), ["first"]);
    assert!(index.files_read(platform.files.as_ref(), scope_read, 100), "alone it is read whatever its size");
    assert_eq!(names(&index), ["first", "second"]);
}

/// A binding's file of one platform is part of the binding's scope, R-403, and its C no file of nya's.
#[test]
fn a_binding_stands_in_the_index_once() {
    let platform = platform_with(&[]);
    let bindings = Path::new("/toolchain/bindings");
    for name in ["sdl.ni", "sdl.x86_64-windows.ni", "sdl.inline.c"] {
        platform.files.write(&bindings.join(name), file("begin").as_bytes()).expect("the file writes");
    }
    let index = PublicNames::default();
    index.directories_list(projects(platform.files.as_ref()), &[bindings]);
    assert_eq!(index.paths(&[bindings]), [bindings.join("sdl.ni")]);
}
