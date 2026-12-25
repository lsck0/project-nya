//! Records the build metadata of R-010 for `nya version`: the commit, whether the tree differs from it, the build's
//! time from `SOURCE_DATE_EPOCH` or else the commit's, and the mode, Cargo's profile. It runs again after every commit
//! and every edit of the tree, so it belongs to the package of the executable, which nothing depends on.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros,
    reason = "a build script runs under cargo, outside every simulated run"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const SECONDS_PER_DAY: i64 = 86_400;

fn git(arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(arguments)
        .output()
        .map_err(|error| format!("git {} did not run: {error}", arguments.join(" ")))?;
    if !output.status.success() {
        return Err(format!("git {} failed: {}", arguments.join(" "), String::from_utf8_lossy(&output.stderr).trim()));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|_| format!("git {} printed no UTF-8", arguments.join(" ")))
}

/// The civil date of a day count from 1970-01-01, Howard Hinnant's `civil_from_days`; tests/cli/commands.rs checks
/// what it records against its inverse.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Seconds since the epoch as RFC 3339 in UTC.
fn rfc3339(seconds: i64) -> String {
    let (year, month, day) = civil_from_days(seconds.div_euclid(SECONDS_PER_DAY));
    let second_of_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let (hour, minute, second) = (second_of_day / 3600, second_of_day / 60 % 60, second_of_day % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The files of git's a change of the commit or of the index writes: `HEAD`, the index, and of the refs only the checked
/// out branch's, since the others move with every fetch and with every commit of another worktree. A packed branch has no
/// file until it moves, which its reflog records; without one too the directory it will appear in is watched, and a
/// reftable repository keeps every ref in one directory. cargo takes a missing file as changed, so only those that exist
/// are named.
fn git_paths() -> Result<Vec<String>, String> {
    let path_of = |file: &str| git(&["rev-parse", "--path-format=absolute", "--git-path", file]);
    let mut paths = vec![path_of("HEAD")?, path_of("index")?];
    if git(&["rev-parse", "--show-ref-format"])? == "reftable" {
        // A linked worktree's `HEAD` is in its own directory, the branches in the shared one.
        for directory in ["--git-dir", "--git-common-dir"] {
            paths.push(git(&["rev-parse", "--path-format=absolute", directory])? + "/reftable");
        }
    } else {
        paths.push(path_of("logs/HEAD")?);
        let branch = git(&["rev-parse", "--symbolic-full-name", "HEAD"])?;
        let refs = [path_of(&branch)?, path_of(&format!("logs/{branch}"))?];
        if refs.iter().all(|path| !Path::new(path).exists()) {
            paths.push(path_of("refs/heads")?);
        }
        paths.extend(refs);
    }
    paths.sort();
    paths.dedup();
    paths.retain(|path| Path::new(path).exists());
    Ok(paths)
}

fn main() -> Result<(), String> {
    let root = git(&["rev-parse", "--show-toplevel"])?;
    let commit = git(&["rev-parse", "HEAD"])?;
    let dirty = !git(&["-C", &root, "--no-optional-locks", "status", "--porcelain"])?.is_empty();
    let timestamp = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(text) => text.trim().parse::<i64>().map_err(|error| format!("SOURCE_DATE_EPOCH is `{text}`: {error}"))?,
        Err(_) => {
            let text = git(&["log", "-1", "--format=%ct", "HEAD"])?;
            text.parse::<i64>().map_err(|error| format!("the commit time `{text}` is no number: {error}"))?
        }
    };
    let mode = std::env::var("PROFILE").map_err(|error| format!("Cargo set no PROFILE: {error}"))?;
    // The table of LLVM's arena, so that this binary links its `malloc`, which the archive holds as one member and no
    // other binary names, COMPILER_SPEC, The memory system.
    println!("cargo::rustc-link-arg-bins=-Wl,-u,nya_arena_functions,--export-dynamic-symbol=nya_arena_functions");
    println!("cargo::rustc-env=NYA_BUILD_COMMIT={commit}");
    println!("cargo::rustc-env=NYA_BUILD_DIRTY={dirty}");
    println!("cargo::rustc-env=NYA_BUILD_TIMESTAMP={}", rfc3339(timestamp));
    println!("cargo::rustc-env=NYA_BUILD_MODE={mode}");
    println!("cargo::rerun-if-env-changed=SOURCE_DATE_EPOCH");
    for path in git_paths()? {
        println!("cargo::rerun-if-changed={path}");
    }
    let tracked = git(&["-C", &root, "ls-files"])?;
    let tops: BTreeSet<&str> = tracked.lines().filter_map(|path| path.split('/').next()).collect();
    for top in tops {
        println!("cargo::rerun-if-changed={root}/{top}");
    }
    Ok(())
}
