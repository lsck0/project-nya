//! Whether a test of the gate wrote into the tracked tree. One that plants something there and puts it back leaves the
//! same text with a new time, by which cargo compiles again, and tests beside it read what it planted.
//!
//! 1. `TreeTimes::read` takes the time and the size of every tracked file before the tests.
//! 2. `TreeTimes::written_since` names the files with another one after them.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use crate::Failures;
use crate::change::git;

const STEP: &str = "tree";

/// The state of each tracked file by its path. A file that is not there has none.
pub struct TreeTimes {
    files: BTreeMap<String, Option<FileState>>,
}

#[derive(PartialEq, Eq)]
struct FileState {
    written: SystemTime,
    size: u64,
}

impl TreeTimes {
    pub fn read(root: &Path) -> Result<Self, Failures> {
        let listing = git(STEP, &["ls-files", "-z"], root)?;
        let paths = listing.split('\0').filter(|path| !path.is_empty());
        Ok(Self { files: paths.map(|path| (path.to_owned(), file_state(&root.join(path)))).collect() })
    }

    pub fn written_since(&self, root: &Path) -> Failures {
        let mut failures = Failures::default();
        for (path, state) in &self.files {
            if file_state(&root.join(path)) != *state {
                let message = "was written while the tests ran: a test writes into a copy of its own under target/";
                failures.push(STEP, path, message);
            }
        }
        failures
    }
}

fn file_state(path: &Path) -> Option<FileState> {
    let metadata = fs::symlink_metadata(path).ok()?;
    Some(FileState { written: metadata.modified().ok()?, size: metadata.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::scratch::{Scratch, write};

    #[test]
    fn a_file_put_back_as_it_was_is_named() {
        let scratch = Scratch::new("tree-writes");
        let root = &scratch.0;
        for path in ["kept.md", "planted.md", "removed.md"] {
            write(root, path, "text");
        }
        scratch.commit("first");
        let Ok(times) = TreeTimes::read(root) else { panic!("git lists the files") };
        assert!(times.written_since(root).lines.is_empty());

        write(root, "target/scratch.md", "a test's own");
        fs::remove_file(root.join("removed.md")).expect("the file goes");
        let planted = fs::File::options().write(true).open(root.join("planted.md")).expect("the file opens");
        planted.set_modified(SystemTime::UNIX_EPOCH).expect("its time changes");
        let failures = times.written_since(root).lines;
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert!(failures[0].starts_with("ci: FAIL tree planted.md was written"), "{failures:?}");
        assert!(failures[1].starts_with("ci: FAIL tree removed.md was written"), "{failures:?}");
    }
}
