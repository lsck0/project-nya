//! `nya bind <header>`, R-227, R-304: the `.ni` files of a C header, written under `vendor/` of the working directory.
//! Each file replaces its old one in one step and a file of an earlier bind that no target needs any longer goes, so
//! `vendor/` holds what the header gives now. Diagnostics go to standard error, and to standard output under `json`.

use std::path::Path;

use backend::bind::{
    Binding, INTERFACE_DIRECTORY, INTERFACE_EXTENSION, NamedHeader, TARGETS, WRAPPERS_EXTENSION, header_bind_as,
};
use frontend::diagnostic::{Format, LineIndex, Severity, SourceView};
use harness::jobs::Executor;
use harness::sim::{Platform, Replacement, file_replace};

use crate::commands::Invocation;
use crate::{EXIT_ENVIRONMENT, EXIT_PROGRAM, EXIT_SUCCESS, EXIT_USAGE, Output, diagnostic_render, dump_event};

pub(crate) fn bind(invocation: &Invocation, platform: &Platform, executor: &dyn Executor, output: &Output<'_>) -> u8 {
    output.counts.name(&["errors", "warnings"]);
    let shown = invocation.positionals.first().map_or("", String::as_str);
    let current = match platform.environment.current_directory() {
        Ok(current) => current,
        Err(error) => {
            output.error(&format!("nya bind: the current directory cannot be read: {error}"));
            return EXIT_ENVIRONMENT;
        }
    };
    let header = current.join(shown);
    if shown.is_empty() || !platform.files.exists(&header) || platform.files.read_dir(&header).is_ok() {
        output.error(&format!("nya bind: `{shown}` is no C header"));
        return EXIT_USAGE;
    }
    let header = platform.files.canonicalize(&header).unwrap_or(header);
    let binding = match header_bind_as(platform, executor, NamedHeader { path: &header, name: invocation.text("name") })
    {
        Ok(binding) => binding,
        Err(error) => {
            output.error(&format!("nya bind: {error}"));
            return EXIT_USAGE;
        }
    };
    if invocation.text("compiler_dump").is_some() {
        for target in &binding.targets {
            for item in &target.items {
                let (fields, line) = target.dump(item);
                output.event(&dump_event("bind", fields, &line));
            }
        }
    }
    diagnostics_write(&binding, &current, output);
    if binding.diagnostics.iter().any(|diagnostic| diagnostic.severity == Severity::Error) {
        return EXIT_PROGRAM;
    }
    interfaces_write(&binding, &current.join(INTERFACE_DIRECTORY), platform, output)
}

/// Writes the binding's diagnostics in the order of their places, each path from the working directory where it lies
/// under it.
fn diagnostics_write(binding: &Binding, current: &Path, output: &Output<'_>) {
    let lines: Vec<LineIndex> = binding.files.iter().map(|file| LineIndex::new(&file.bytes)).collect();
    let views: Vec<SourceView<'_>> = binding
        .files
        .iter()
        .zip(&lines)
        .map(|(file, lines)| {
            let path = Path::new(&file.path).strip_prefix(current).ok().and_then(Path::to_str).unwrap_or(&file.path);
            SourceView { path, source: &file.bytes, lines }
        })
        .collect();
    let mut order: Vec<&_> = binding.diagnostics.iter().collect();
    order.sort_by_key(|diagnostic| {
        let place = diagnostic.primary().map(|label| (views[label.span.file.0 as usize].path, label.span.start));
        (diagnostic.severity == Severity::Warning, place)
    });
    for diagnostic in order {
        match output.format {
            Format::Json => output.diagnostic(diagnostic, &views),
            format => {
                output.counts.add(if diagnostic.severity == Severity::Error { "errors" } else { "warnings" }, 1);
                // Without colour, since only standard output is asked whether it is a terminal.
                let text = diagnostic_render(diagnostic, &views, format, false);
                output.console.error_write(text.as_bytes());
            }
        }
    }
}

fn interfaces_write(binding: &Binding, directory: &Path, platform: &Platform, output: &Output<'_>) -> u8 {
    for interface in &binding.interfaces {
        let path = directory.join(&interface.file_name);
        let after = interface.text.as_bytes().to_vec();
        // `file_replace` is for a file that exists.
        let written = if platform.files.exists(&path) {
            platform.files.read(&path).and_then(|before| {
                let replacement = Replacement { path: path.clone(), before, after };
                file_replace(platform.files.as_ref(), &replacement).map(drop).map_err(|failed| failed.error)
            })
        } else {
            platform.files.write_synced(&path, &after)
        };
        if let Err(error) = written {
            output.error(&format!("nya bind: `{}` was not written: {error}", path.display()));
            return EXIT_ENVIRONMENT;
        }
    }
    let stem = binding.interfaces.first().map_or("", |common| common.file_name.as_str());
    let stem = stem.trim_end_matches(INTERFACE_EXTENSION).trim_end_matches('.');
    let names = TARGETS
        .iter()
        .flat_map(|target| {
            [INTERFACE_EXTENSION, WRAPPERS_EXTENSION].map(|extension| format!("{stem}.{}.{extension}", target.name))
        })
        .chain([format!("{stem}.{WRAPPERS_EXTENSION}")]);
    for name in names {
        let path = directory.join(&name);
        if binding.interfaces.iter().any(|interface| interface.file_name == name) || !platform.files.exists(&path) {
            continue;
        }
        if let Err(error) = platform.files.remove_file(&path) {
            output.error(&format!("nya bind: `{}`, of an earlier bind, was not removed: {error}", path.display()));
            return EXIT_ENVIRONMENT;
        }
    }
    if let Err(error) = platform.files.directory_sync(directory) {
        output.error(&format!("nya bind: `{}` was not synced to the disk: {error}", directory.display()));
        return EXIT_ENVIRONMENT;
    }
    EXIT_SUCCESS
}
