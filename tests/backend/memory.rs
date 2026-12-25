//! What the compiler refuses of `crates/nya_native/src/memory.rs`: each lifetime rule of the memory system is a program
//! that breaks it and does not compile, beside one that keeps it and does. What the memory does at run time is tested
//! in the file itself, where Miri reaches it, and by the `memory` fuzz target.

use std::path::Path;

use harness::sim::{Platform, ProcessCommand, ProcessOutput};

use super::BUILD_DIRECTORY;

const MEMORY_SOURCE: &str = "crates/nya_native/src/memory.rs";
const LIBRARY: &str = "libmemory.rlib";

/// A rule, a function body that keeps it, one that breaks it, and the code of the error that refuses the second.
struct RefusedCase {
    rule: &'static str,
    kept: &'static str,
    broken: &'static str,
    code: &'static str,
}

const CASES: &[RefusedCase] = &[
    RefusedCase {
        rule: "a column stays in its scope",
        kept: "let length = scratch_with(|scratch| scratch.filled(3, 1u8).len()); assert_eq!(length, 3);",
        broken: "let column = scratch_with(|scratch| scratch.filled(3, 1u8)); assert_eq!(column.len(), 3);",
        code: "",
    },
    RefusedCase {
        rule: "a frozen slice stays in its scope",
        kept: "let sum = scratch_with(|scratch| scratch.filled(3, 1u8).freeze()[0]); assert_eq!(sum, 1);",
        broken: "let rows = scratch_with(|scratch| scratch.filled(3, 1u8).freeze()); assert_eq!(rows[0], 1);",
        code: "",
    },
    RefusedCase {
        rule: "a scope's handle stays in it",
        kept: "scratch_with(|scratch| { let same = scratch; same.column::<u8>(1).push(1); });",
        broken: "let mut kept = None; scratch_with(|scratch| kept = Some(scratch)); drop(kept);",
        code: "E0521",
    },
    RefusedCase {
        rule: "an inner scope's column is not stored in an outer variable",
        kept: "scratch_with(|outer| { let mut kept = outer.column::<u8>(0);
                   outer.scope(|_| kept = outer.filled(1, 1)); assert_eq!(kept.len(), 1); });",
        broken: "scratch_with(|outer| { let mut kept = outer.column::<u8>(0);
                     outer.scope(|inner| kept = inner.filled(1, 1)); assert_eq!(kept.len(), 1); });",
        code: "E0521",
    },
    RefusedCase {
        rule: "an inner scope's slice is not a row of an outer column",
        kept: "scratch_with(|outer| { let mut rows = outer.column::<&[u8]>(1);
                   outer.scope(|_| rows.push(outer.filled(1, 1).freeze())); });",
        broken: "scratch_with(|outer| { let mut rows = outer.column::<&[u8]>(1);
                     outer.scope(|inner| rows.push(inner.filled(1, 1).freeze())); });",
        code: "E0521",
    },
    RefusedCase {
        rule: "an inner handle is not an outer one",
        kept: "scratch_with(|outer| { let mut handle = outer;
                   outer.scope(|_| handle = outer); drop(handle.column::<u8>(1)); });",
        broken: "scratch_with(|outer| { let mut handle = outer;
                     outer.scope(|inner| handle = inner); drop(handle.column::<u8>(1)); });",
        code: "E0521",
    },
    RefusedCase {
        rule: "a handle stays on its thread",
        kept: "scratch_with(|scratch| std::thread::scope(|threads| {
                   threads.spawn(|| scratch_with(|own| own.column::<u8>(1).push(1))); scratch.column::<u8>(1); }));",
        broken: "scratch_with(|scratch| std::thread::scope(|threads| {
                     threads.spawn(move || scratch.column::<u8>(1).push(1)); }));",
        code: "E0277",
    },
    RefusedCase {
        rule: "a column stays on its thread",
        kept: "scratch_with(|scratch| std::thread::scope(|threads| { let rows = scratch.filled(1, 1u8).freeze();
                   threads.spawn(move || assert_eq!(rows[0], 1)); }));",
        broken: "scratch_with(|scratch| std::thread::scope(|threads| { let mut column = scratch.filled(1, 1u8);
                     threads.spawn(move || column.push(1)); }));",
        code: "E0277",
    },
    RefusedCase {
        rule: "a column does not change under a slice of it",
        kept: "scratch_with(|scratch| { let mut column = scratch.filled(1, 1u8); let first = column[0];
                   column.push(first); });",
        broken: "scratch_with(|scratch| { let mut column = scratch.filled(1, 1u8); let first = &column[0];
                     column.push(2); assert_eq!(*first, 1); });",
        code: "E0502",
    },
    RefusedCase {
        rule: "an owned column does not end under a slice of it",
        kept: "let mut column = OwnedColumn::<u8>::default(); column.push(1);
               let rows = &column[..]; assert_eq!(rows[0], 1);",
        broken: "let mut column = OwnedColumn::<u8>::default(); column.push(1);
                 let rows = &column[..]; drop(column); assert_eq!(rows[0], 1);",
        code: "E0505",
    },
    RefusedCase {
        rule: "an answer's slice does not outlive its handle",
        kept: "let rows = answer(); let clone = rows.clone(); drop(rows); assert_eq!(clone.columns().0, [1]);",
        broken: "let rows = answer(); let clone = rows.clone(); let bytes = rows.columns().0;
                 drop(rows); assert_eq!(bytes, [1]); drop(clone);",
        code: "E0505",
    },
    RefusedCase {
        rule: "an answer is not written",
        kept: "let rows = answer(); assert_eq!(rows.columns().0[0], 1);",
        broken: "let rows = answer(); rows.columns().0[0] = 2;",
        code: "E0594",
    },
    RefusedCase {
        rule: "an answer keeps no borrow",
        kept: "let kept: Option<Rows<(&'static str,)>> = None; drop(kept);",
        broken: "let text = String::from(\"text\"); let row = [&text[..]];
                 let kept: Rows<(&str,)> = store().append(Life::File, (&row[..],)); drop(text); drop(kept);",
        code: "E0597",
    },
    RefusedCase {
        rule: "an answer's rows are read on every thread",
        kept: "fn shared<T: Sync>(_: T) {} shared(answer());",
        broken: "type Cells = Rows<(std::ptr::NonNull<u8>,)>; fn shared<T: Sync>(_: T) {} shared(Cells::default());",
        code: "E0277",
    },
    RefusedCase {
        rule: "the types of an answer's columns are this file's to name",
        kept: "fn named<Columns: ColumnTypes>() {} named::<(u8, u16)>();",
        broken: "struct Mine; impl ColumnTypes for Mine {}",
        code: "E0277",
    },
    RefusedCase {
        rule: "a span has one owner",
        kept: "let span = Memory::new(Box::new(Unlimited)).take(1); let moved = span; drop(moved);",
        broken: "let span = Memory::new(Box::new(Unlimited)).take(1); let copy = span.clone(); drop((span, copy));",
        code: "E0599",
    },
    RefusedCase {
        rule: "a row has a size",
        kept: "OwnedColumn::<u8>::default().push(1);",
        broken: "OwnedColumn::<()>::default().push(());",
        code: "E0080",
    },
    RefusedCase {
        rule: "a row is aligned to 16 bytes at most",
        kept: "#[repr(align(16))] #[derive(Clone, Copy)] struct Row(u8);
               scratch_with(|scratch| assert_eq!(scratch.filled(1, Row(1))[0].0, 1));",
        broken: "#[repr(align(32))] #[derive(Clone, Copy)] struct Row(u8);
                 scratch_with(|scratch| assert_eq!(scratch.filled(1, Row(1))[0].0, 1));",
        code: "E0080",
    },
    RefusedCase {
        rule: "a row of an answer is aligned to 16 bytes at most",
        kept: "drop(store().append::<(u128,)>(Life::File, (&[1],)));",
        broken: "#[repr(align(32))] #[derive(Clone, Copy, PartialEq, Eq, Hash)] struct Row(u8);
                 drop(store().append::<(Row,)>(Life::File, (&[Row(1)],)));",
        code: "E0080",
    },
];

/// The program around a case's body.
fn program(body: &str) -> String {
    format!(
        "#![allow(unused)]\nuse memory::*;\n\
         fn store() -> KeptStore {{ KeptStore::new(Memory::new(Box::new(Unlimited)), 0) }}\n\
         fn answer() -> Rows<(u8,)> {{ store().append(Life::File, (&[1u8][..],)) }}\n\
         fn main() {{ {body} }}\n"
    )
}

/// Runs the pinned rustc over `source` in the test's directory.
fn rustc_run(platform: &Platform, source: &str, arguments: &[&str]) -> ProcessOutput {
    let program = platform.environment.variable("RUSTC").unwrap_or_else(|| "rustc".to_owned());
    let directory = format!("{BUILD_DIRECTORY}/memory");
    let mut arguments: Vec<String> = arguments.iter().map(|&argument| argument.to_owned()).collect();
    arguments.extend(["--edition=2024", "-Clinker=clang", "--out-dir", &directory, source].map(str::to_owned));
    let command = ProcessCommand { program: program.into(), arguments, directory: None, environment: Vec::new() };
    platform.processes.run(&command).expect("rustc runs")
}

#[test]
fn memory_misused_does_not_compile() {
    let platform = Platform::real();
    let library = rustc_run(&platform, MEMORY_SOURCE, &["--crate-type=lib", "--crate-name=memory", "--emit=link"]);
    assert_eq!(library.code, Some(0), "{}", String::from_utf8_lossy(&library.stderr));
    let library = format!("--extern=memory={BUILD_DIRECTORY}/memory/{LIBRARY}");
    let compile = |name: &str, body: &str| {
        let source = format!("{BUILD_DIRECTORY}/memory/{name}.rs");
        platform.files.write(Path::new(&source), program(body).as_bytes()).expect("the case is written");
        // A const assert is evaluated with the code that reaches it, so the case is built past its metadata.
        let output = rustc_run(&platform, &source, &["--emit=obj", "--error-format=short", &library]);
        (output.code, String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let mut failures = Vec::new();
    for (index, case) in CASES.iter().enumerate() {
        let (code, stderr) = compile(&format!("kept_{index}"), case.kept);
        if code != Some(0) {
            failures.push(format!("{}: what keeps the rule does not compile: {stderr}", case.rule));
        }
        let (code, stderr) = compile(&format!("broken_{index}"), case.broken);
        let expected = if case.code.is_empty() { "lifetime may not live long enough" } else { case.code };
        if code == Some(0) || !stderr.contains(expected) {
            failures.push(format!("{}: what breaks it gives no {expected} but {code:?}: {stderr}", case.rule));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
