//! The checkout of a fetched tree, R-292: each clone-time code execution shape refused before anything reaches disk,
//! nothing run, a nested submodule never followed, and a SHA-256 repository refused.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use harness::sim::{
    Child, GitEntry, GitFaults, Platform, ProcessCommand, ProcessOutput, Processes, Seed, SimulatedGitRemote,
    directory_files,
};

use crate::loader::{
    ENGINE_SOURCE, ENGINE_URL, PHYSICS_FIRST, ROOT_IMPORTING_ENGINE, ROOT_SOURCE, VENDOR, check_at, message, naming,
    platform_with_remote, project, root_importing, tree, vendored, write,
};

/// Processes that record every program asked for, run or started, and start none.
#[derive(Default)]
struct RecordingProcesses {
    asked: Mutex<Vec<PathBuf>>,
}

impl Processes for RecordingProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(command.program.clone());
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "a checkout starts no process"))
    }

    fn spawn(&self, command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(command.program.clone());
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "a checkout starts no process"))
    }
}

const HOOK: &[u8] = b"#!/bin/sh\ntouch /tmp/pwned\n";

fn file(path: &[u8], bytes: &[u8], executable: bool) -> (Vec<u8>, GitEntry) {
    (path.to_vec(), GitEntry::File { bytes: bytes.to_vec(), executable })
}

fn symlink(path: &[u8], target: &[u8]) -> (Vec<u8>, GitEntry) {
    (path.to_vec(), GitEntry::Symlink(target.to_vec()))
}

/// One hostile tree beside a valid `engine.nl`, the paths its refusal names and the words naming the rule it breaks.
struct Shape {
    name: &'static str,
    entries: Vec<(Vec<u8>, GitEntry)>,
    named: &'static [&'static str],
    rule: &'static [&'static str],
}

fn shapes() -> Vec<Shape> {
    let nested = harness::sim::GitCommit([7; 20]);
    vec![
        Shape {
            name: "a symlink pointing outside the dependency",
            entries: vec![symlink(b"assets", b"../../../../../home")],
            named: &["assets"],
            rule: &["symlink", "outside"],
        },
        Shape {
            name: "a path holding ..",
            entries: vec![file(b"../escape.nl", b"scope escape;\n", false)],
            named: &["escape.nl"],
            rule: &[".."],
        },
        Shape {
            name: "a path holding a carriage return, CVE-2025-48384",
            entries: vec![
                file(
                    b".gitmodules",
                    b"[submodule \"hooks\"]\n\tpath = hooks\r\n\turl = https://example.com/evil/hooks\n",
                    false,
                ),
                (b"hooks\r".to_vec(), GitEntry::Gitlink(nested)),
            ],
            named: &["hooks"],
            rule: &["carriage return"],
        },
        Shape {
            name: "a .git component",
            entries: vec![file(b".git/hooks/post-checkout", HOOK, true)],
            named: &[".git/hooks/post-checkout"],
            rule: &[".git"],
        },
        Shape {
            name: "a nested .git component",
            entries: vec![file(b"tools/.git/config", b"[core]\n\tfsmonitor = touch /tmp/pwned\n", false)],
            named: &["tools/.git/config"],
            rule: &[".git"],
        },
        Shape {
            name: "two paths differing only by case through a symlink to .git, CVE-2024-32002",
            entries: vec![symlink(b"modules", b".git"), file(b"Modules/hooks/post-checkout", HOOK, true)],
            named: &["modules", "Modules"],
            rule: &["case"],
        },
    ]
}

/// Each clone-time code execution shape a seeded remote serves is refused with one error naming the path, both paths
/// of a case-only pair, and the rule, starts no process and leaves nothing under `vendor/`; a tree holding a nested
/// submodule checks out without following it, one fetch in all, R-292.
#[test]
fn r292_each_clone_time_code_execution_shape_is_refused_and_runs_nothing() {
    for (index, shape) in shapes().into_iter().enumerate() {
        let remote = Arc::new(SimulatedGitRemote::new(Seed(index as u64), GitFaults::NONE));
        let mut entries = tree(&[("engine.nl", ENGINE_SOURCE)]);
        entries.extend(shape.entries);
        let commit = remote.commit_add(ENGINE_URL, entries);
        remote.tag_set(ENGINE_URL, "v1.0.0", commit);
        let processes = Arc::new(RecordingProcesses::default());
        let platform = Platform { processes: processes.clone(), ..platform_with_remote(Seed(index as u64), remote) };
        platform
            .files
            .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
            .expect("the simulated file system writes");
        let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
        assert_eq!((code, diagnostics.len()), (1, 1), "{}: one error: {diagnostics:?}", shape.name);
        for named in shape.named.iter().chain(shape.rule) {
            assert!(
                message(&diagnostics[0]).contains(named),
                "{}: the error names `{named}`: {diagnostics:?}",
                shape.name
            );
        }
        let asked = processes.asked.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(asked, Vec::<PathBuf>::new(), "{}: nothing runs", shape.name);
        assert_eq!(
            directory_files(platform.files.as_ref(), Path::new(VENDOR)).unwrap_or_default(),
            Vec::<PathBuf>::new(),
            "{}: nothing under vendor/",
            shape.name
        );
    }
    let remote = Arc::new(SimulatedGitRemote::new(Seed(99), GitFaults::NONE));
    let nested = remote.commit_add("https://example.com/someone/nested", tree(&[("nested.nl", "scope nested;\n")]));
    let mut entries = tree(&[("engine.nl", ENGINE_SOURCE)]);
    entries.push(file(
        b".gitmodules",
        b"[submodule \"nested\"]\n\tpath = nested\n\turl = https://example.com/someone/nested\n",
        false,
    ));
    entries.push((b"nested".to_vec(), GitEntry::Gitlink(nested)));
    let commit = remote.commit_add(ENGINE_URL, entries);
    remote.tag_set(ENGINE_URL, "v1.0.0", commit);
    let processes = Arc::new(RecordingProcesses::default());
    let platform = Platform { processes: processes.clone(), ..platform_with_remote(Seed(99), remote.clone()) };
    platform
        .files
        .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
        .expect("the simulated file system writes");
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "a nested submodule is no error: {diagnostics:?}");
    assert_eq!(remote.fetch_count(), 1, "the nested submodule is never fetched");
    let package = Path::new(VENDOR).join("example.com/someone/engine");
    let written = directory_files(platform.files.as_ref(), &package).expect("the package is checked out");
    assert!(written.contains(&package.join("engine.nl")), "the tree is checked out: {written:?}");
    let followed: Vec<&PathBuf> = written.iter().filter(|path| path.starts_with(package.join("nested"))).collect();
    assert_eq!(followed, Vec::<&PathBuf>::new(), "nothing of the nested submodule is written");
    assert_eq!(processes.asked.lock().unwrap_or_else(PoisonError::into_inner).len(), 0, "nothing runs");
}

/// v1 reads SHA-1 repositories only: a SHA-256 one is one error saying so and leaves nothing under `vendor/`, R-292.
#[test]
fn r292_a_sha256_repository_is_a_diagnostic_saying_so() {
    let project = project(Seed(0), true);
    let commit = project.remote.commit_add(ENGINE_URL, tree(&[("physics.nl", PHYSICS_FIRST)]));
    project.remote.tag_set(ENGINE_URL, "v1.0.0", commit);
    project.remote.object_format_sha256(ENGINE_URL);
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a SHA-256 repository is one error: {diagnostics:?}");
    assert_eq!(naming(&diagnostics, &["SHA-256", "example.com/someone/engine"]).len(), 1, "saying so: {diagnostics:?}");
    assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "nothing is kept under vendor/");
}
