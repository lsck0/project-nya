//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once, OnceLock};

#[cfg(feature = "backend")]
use backend::bind::{INTERFACE_EXTENSION, header_bind};
#[cfg(feature = "backend")]
use backend::codegen_llvm::{
    CodegenError, CodegenOptions, MODULE_FUNCTIONS_MAX, REPORT_OBJECT, TARGETS, Target, modules_generate,
};
#[cfg(feature = "backend")]
use backend::codegen_spirv::{Form, shader_generate};
#[cfg(feature = "backend")]
use backend::ir::{Module, VerifyError};
use frontend::check::{
    CheckedBody, Expression, FunctionInput, Implementation, InputMissing, Place, SignatureKind, Statement,
};
use frontend::constant::{ConstantData, DataTarget, EMPTY_ADDRESS};
use frontend::database::{
    Database, Declaration, DeclarationEntry, DeclarationKind, DeclarationSyntax, Instance, PlacedDeclaration,
    SourceFile, SourceText,
};
use frontend::diagnostic::{
    Applicability, Code, Diagnostic, Edit, FileId, LineIndex, NoteKind, Severity, SourceView, Span, diagnostic_json,
    render_human, render_json, render_short, render_terminal,
};
use frontend::exact::Number;
use frontend::interpret::{Object, Pointer, Value};
use frontend::lang::{self, Integer, LiteralError, Scalar};
use frontend::loader::{self, Layout, Library};
use frontend::outline::OutlineEntry;
use frontend::precedence::FoldedChains;
use frontend::query;
use harness::crash::{NotSupported, not_supported};
use harness::jobs::{self, SimulatedExecutor, ThreadExecutor};
use harness::memory::{self, Column, KeptStore, Life, Memory, OwnedColumn, Rows, Scratch, scratch_with};
use harness::sim::{Faults, Platform, Random, Seed};

use crate::checkout::{SHADER_COMPILER, library_path, std_reached};
use crate::kept::kept_run;
use crate::oracle::{Associates, ChainError, ChainRole, ChainToken, GroupGraph, OperatorGroup, precedence_climb};

use crate::evaluate;
#[cfg(feature = "backend")]
use crate::executors::LoweringBug;
use crate::generate_body::program_check;
#[cfg(feature = "backend")]
use crate::generate_header::header_random;
#[cfg(feature = "backend")]
use crate::generate_ir::{module_halves, module_random, module_random_blocks};
#[cfg(feature = "backend")]
use crate::generate_shader::{DEPTH_MAX, naga_accepts, shader_random};
use crate::overloads::{self, Candidate, OverloadCase, OverloadSet, overload_generate, overload_judge};
use crate::session::{SESSION_LIBRARY_PATH, Script, document_place, edits_apply};

/// The most functions one `codegen` input's module holds.
#[cfg(feature = "backend")]
const CODEGEN_FUNCTIONS_MAX: u8 = 8;

/// No panic; the tokens' bytes give the input, and `Eof` is the last token and the only one.
pub fn lex(bytes: &[u8]) {
    let tokens = frontend::syntax::lex(bytes);
    let texts: Vec<u8> = (0..tokens.count())
        .flat_map(|token| tokens.written(frontend::syntax::TokenIndex(token), bytes))
        .copied()
        .collect();
    assert_eq!(texts, bytes, "the tokens' bytes concatenate to the input");
    let eof_count = tokens.kinds.iter().filter(|&&kind| kind == frontend::syntax::TokenKind::Eof).count();
    assert_eq!(eof_count, 1, "one `Eof` token");
    assert_eq!(tokens.kinds.last(), Some(&frontend::syntax::TokenKind::Eof), "`Eof` is the last token");
}

/// `text` without its SGR escapes, `ESC [ ... m`.
fn colour_stripped(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        plain.push_str(part.split_once('m').map_or("", |(_, rest)| rest));
    }
    plain
}

/// A line and a column of `source` counted byte by byte, the oracle of the renderer's line index.
fn position_oracle(source: &[u8], offset: usize) -> (u64, u64) {
    let before = &source[..offset.min(source.len())];
    let line_start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |newline| newline + 1);
    (before.iter().filter(|byte| **byte == b'\n').count() as u64 + 1, (before.len() - line_start) as u64 + 1)
}

/// Whether a terminal acts on `character` instead of showing it: a control character or a bidirectional override.
fn drives_terminal(character: char) -> bool {
    character.is_control()
        || ('\u{202a}'..='\u{202e}').contains(&character)
        || ('\u{2066}'..='\u{2069}').contains(&character)
}

/// The diagnostic `bytes` give over two files, R-140: 16 bytes draw its shape, the rest is split into the two sources,
/// whose own text is also the message, the labels, the note and the edit, so each holds any byte the renderer meets.
/// No panic; stripping the terminal form's colour gives the plain one; no form holds a control character or a
/// bidirectional override but the text forms' line breaks and tabs and the JSON line's end, and that line parses to
/// the event; the short form is one line and one more per secondary span; every JSON span carries its bytes' text and
/// the lines and columns a byte count gives.
pub fn render(bytes: &[u8]) {
    let (shape, rest) = bytes.split_at(bytes.len().min(16));
    let byte = |index: usize| shape.get(index).copied().unwrap_or(0);
    let scaled = |index: usize, length: usize| usize::from(byte(index)) * length / usize::from(u8::MAX);
    let sources = rest.split_at(scaled(0, rest.len()));
    let sources = [sources.0, sources.1];
    let lines = sources.map(LineIndex::new);
    let files: Vec<SourceView<'_>> = ["/project/main.nl", "/project/other.nl"]
        .into_iter()
        .zip(sources)
        .zip(&lines)
        .map(|((path, source), lines)| SourceView { path, source, lines })
        .collect();
    // The third file has no view, as a file the caller did not give.
    let span = |index: usize| {
        let file = usize::from(byte(index)) % 3;
        let length = sources.get(file).map_or(0, |source| source.len());
        let (start, end) = (scaled(index + 1, length) as u32, scaled(index + 2, length) as u32);
        Span::new(FileId(file as u32), start, end)
    };
    let text = |index: usize| String::from_utf8_lossy(&rest[scaled(index, rest.len())..]).into_owned();
    let applicability = if byte(1) & 1 == 0 { Applicability::Certain } else { Applicability::Suggested };
    let severity = if byte(1) & 2 == 0 { Severity::Error } else { Severity::Warning };
    let mut diagnostic = Diagnostic::new(severity, Code::InvalidToken, text(2)).with_primary(span(3), text(6));
    for secondary in 0..usize::from(byte(1) >> 2 & 3) {
        diagnostic = diagnostic.with_secondary(span(7 + secondary), text(8 + secondary));
    }
    if byte(1) & 16 != 0 {
        diagnostic = diagnostic.with_note(text(11));
    }
    if byte(1) & 32 != 0 {
        diagnostic = diagnostic.with_help(text(12));
    }
    if byte(1) & 64 != 0 {
        diagnostic = diagnostic.with_edit(applicability, span(13), text(11));
    }
    let human = render_human(&diagnostic, &files);
    let is_plain = |text: &str| !text.chars().any(|character| drives_terminal(character) && character != '\t');
    // Split at the line feeds alone: `lines` would drop a carriage return at a line's end unseen.
    assert!(human.split('\n').all(is_plain), "a control character reached the page: {human:?}");
    assert_eq!(colour_stripped(&render_terminal(&diagnostic, &files)), human, "the plain form with colour added");
    let short = render_short(&diagnostic, &files);
    assert_eq!(short.lines().count(), diagnostic.labels.len(), "a line, and one per secondary span: {short:?}");
    assert!(short.split('\n').all(is_plain), "a control character reached the line: {short:?}");
    let event = diagnostic_json(&diagnostic, &files);
    let json = render_json(&diagnostic, &files);
    let line = json.strip_suffix('\n').expect("the JSON form ends its line");
    assert!(!line.chars().any(drives_terminal), "a control character reached the JSON line: {line:?}");
    assert_eq!(line.parse().ok().as_ref(), Some(&event), "the JSON line parses back to the event");
    let written = event["spans"].as_array().map(Vec::as_slice).unwrap_or_default();
    assert_eq!(written.len(), diagnostic.labels.len(), "every label is a span");
    for (label, written) in diagnostic.labels.iter().zip(written) {
        let Some(source) = sources.get(label.span.file.0 as usize) else { continue };
        let (start, end) = (label.span.start as usize, label.span.end as usize);
        let numbers = |names: [&str; 2]| names.map(|name| written[name].as_u64());
        let (line, column) = position_oracle(source, start);
        let (end_line, end_column) = position_oracle(source, end);
        assert_eq!(numbers(["line", "column"]), [Some(line), Some(column)], "the span's start: {written}");
        assert_eq!(numbers(["end_line", "end_column"]), [Some(end_line), Some(end_column)], "its end: {written}");
        assert_eq!(written["text"].as_str(), Some(&*String::from_utf8_lossy(&source[start..end])), "its text");
    }
}

const INCREMENTAL_PATH: &str = "/project/main.nl";

/// A declaration as two databases can compare it: its stable key, its kind and both its copies.
type DeclarationSeen =
    ((String, u128, u32), &'static str, Option<Arc<DeclarationSyntax>>, Option<Arc<DeclarationSyntax>>);

fn declarations_seen(database: &Database, file: SourceFile) -> Vec<DeclarationSeen> {
    let summary = database.file_summary(file);
    let mut seen: Vec<DeclarationSeen> = summary
        .declarations
        .iter()
        .zip(&summary.entries)
        .map(|(&declaration, entry)| {
            let key = database.declaration_key(declaration);
            (
                (key.name.to_owned(), key.signature, key.ordinal),
                entry.kind.name(),
                database.declaration_syntax(declaration),
                database.signature_syntax(declaration),
            )
        })
        .collect();
    seen.sort_by(|left, right| left.0.cmp(&right.0));
    seen
}

/// A constant of a body as two databases can compare it: the names and signatures of the functions that hold it, itself
/// last, and both its copies.
type BodyConstantSeen = (Vec<(String, u128, u32)>, Option<Arc<DeclarationSyntax>>, Option<Arc<DeclarationSyntax>>);

fn body_constants_seen(database: &Database, file: SourceFile) -> Vec<BodyConstantSeen> {
    let mut seen = Vec::new();
    for declaration in database.declarations(file).into_iter().filter(|one| one.owner(database).is_some()) {
        let mut keys = Vec::new();
        let mut holder = Some(declaration);
        while let Some(held) = holder {
            let key = database.declaration_key(held);
            keys.push((key.name.to_owned(), key.signature, key.ordinal));
            holder = held.owner(database);
        }
        keys.reverse();
        seen.push((keys, database.declaration_syntax(declaration), database.signature_syntax(declaration)));
    }
    seen
}

fn database_fresh(text: &[u8]) -> (Database, SourceFile) {
    database_fresh_at(INCREMENTAL_PATH, text)
}

fn database_fresh_at(path: &str, text: &[u8]) -> (Database, SourceFile) {
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, SHADER_COMPILER);
    let edit = database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(text.to_vec())]);
    (database, edit.added[0])
}

/// An edit answers as a fresh database does, R-381: the first byte splits the rest into a file's text before and
/// after the edit, and the edited database's summary, diagnostics and declaration copies equal those of a database
/// built from the new text alone, its `Edit::changed` naming exactly the keys whose copies differ.
pub fn incremental_edit(bytes: &[u8]) {
    let Some((&split, rest)) = bytes.split_first() else { return };
    let (before, after) = rest.split_at(usize::from(split) * rest.len() / usize::from(u8::MAX));
    let (mut edited, file) = database_fresh(before);
    edited.precedence_hold();
    let old = declarations_seen(&edited, file);
    body_constants_seen(&edited, file);
    let edit = edited.apply_edit(&[PathBuf::from(INCREMENTAL_PATH)], vec![SourceText::read(after.to_vec())]);
    assert!(edit.added.is_empty(), "an edit of a held path adds no file");
    let (fresh, fresh_file) = database_fresh(after);
    let new = declarations_seen(&fresh, fresh_file);
    assert_eq!(declarations_seen(&edited, file), new, "the edited database's declarations are the fresh ones");
    let constants = body_constants_seen(&fresh, fresh_file);
    assert_eq!(body_constants_seen(&edited, file), constants, "the constants of bodies are the fresh ones");
    assert_eq!(edited.file_diagnostics(file), fresh.file_diagnostics(fresh_file), "the diagnostics are the fresh ones");
    let folds = |database: &Database, file| {
        let folded = harness::crash::not_supported_catch(|| database.file_fold_diagnostics(file));
        folded.map_err(|harness::crash::NotSupported(phase)| phase)
    };
    assert_eq!(folds(&edited, file), folds(&fresh, fresh_file), "the chains fold by the groups a fresh table holds");
    let summary_of = |database: &Database, file| {
        let summary = database.file_summary(file);
        (summary.scope_name().to_owned(), summary.entries.clone(), summary.imports.clone(), summary.text.clone())
    };
    assert_eq!(summary_of(&edited, file), summary_of(&fresh, fresh_file), "the summary is the fresh one");
    let mut changed: Vec<(String, u128, u32)> = edit
        .changed
        .iter()
        .map(|&declaration| {
            let key = edited.declaration_key(declaration);
            (key.name.to_owned(), key.signature, key.ordinal)
        })
        .collect();
    changed.sort();
    let mut differing: Vec<(String, u128, u32)> = old
        .iter()
        .filter(|seen| new.iter().find(|other| other.0 == seen.0).is_none_or(|other| other.2 != seen.2))
        .chain(new.iter().filter(|seen| old.iter().all(|other| other.0 != seen.0)))
        .map(|seen| seen.0.clone())
        .collect();
    differing.sort();
    differing.dedup();
    assert_eq!(changed, differing, "the edit names exactly the declarations whose copies differ");
    assert_eq!(edited.path(file), Path::new(INCREMENTAL_PATH));
}

const OUTLINE_PATH: &str = "/toolchain/std/outlined.nl";

/// The outline of a file of `std/` says of it what its tree does: the same scope name and imports, the same
/// declarations in the same order with their names, kinds, marks and places, and a declaration parsed from its own bytes
/// is the copy taken from the whole tree. A file that does not parse whole is held to bounds alone, since its
/// mistakes are reported where a declaration is read.
pub fn outline(bytes: &[u8]) {
    let (outlined, file) = database_fresh_at(OUTLINE_PATH, bytes);
    let Some(outline) = outlined.file_outline(file) else { return };
    let mut before = [0, 0];
    let mut named_before = 0;
    for entry in &outline.entries {
        // The names of one scope pattern share the bytes of its statement and stand in it in source order.
        let shares = entry.in_pattern && entry.span == before;
        let start = if shares { named_before } else { before[1].max(entry.span[0]) };
        let ordered = [entry.span[0], start, entry.name[0], entry.owner_end, entry.name[1], entry.span[1]];
        assert!(ordered.is_sorted(), "an entry's places are in order: {entry:?}");
        assert_eq!(bytes.get(entry.span[1] as usize - 1), Some(&b';'), "a declaration ends at its `;`");
        assert_eq!(outline.find(entry.key, entry.ordinal), Some(entry), "an entry is found by its name");
        before = entry.span;
        named_before = entry.name[1];
    }
    let (whole, whole_file) = database_fresh_at(INCREMENTAL_PATH, bytes);
    if !whole.file_diagnostics(whole_file).is_empty() {
        return;
    }
    assert_eq!(outlined.file_head(file), whole.file_head(whole_file), "the scope name and the imports");
    let (named, summary) = (outlined.file_summary(file), whole.file_summary(whole_file));
    // The names a pattern binds of an import with arguments are P5's: the tree gives one declaration without a name.
    let is_nameless_import =
        |read: &DeclarationEntry| read.kind == DeclarationKind::Import && summary.text_of(read.name).is_empty();
    let is_awaited = |entry: &OutlineEntry| entry.kind == DeclarationKind::Import && entry.in_pattern;
    let read = (0..summary.entries.len()).filter(|&index| !is_nameless_import(&summary.entries[index]));
    let outlined_entries = (0..outline.entries.len()).filter(|&index| !is_awaited(&outline.entries[index]));
    assert_eq!(outlined_entries.clone().count(), read.clone().count(), "as many declarations");
    for (index, read_index) in outlined_entries.zip(read) {
        let entry = &outline.entries[index];
        let (declaration, copied) = (named.declarations[read_index], summary.declarations[read_index]);
        let read = &summary.entries[read_index];
        assert_eq!((entry.kind, entry.public, entry.span[0]), (read.kind, read.public, read.start), "{entry:?}");
        let key = outlined.declaration_key(declaration);
        assert_eq!((key.signature, key.ordinal), (u128::from(entry.key), entry.ordinal), "{entry:?}");
        assert_eq!(key.name, whole.declaration_key(copied).name, "{entry:?}");
        assert_eq!(outlined.declaration_syntax(declaration), whole.declaration_syntax(copied), "{entry:?}");
        assert_eq!(outlined.signature_syntax(declaration), whole.signature_syntax(copied), "{entry:?}");
    }
}

/// No panic; the hand parser and the tree-sitter grammar of R-007 accept alike: a tree without an error node from one
/// is one from the other, COMPILER_SPEC, Pipeline and data structures, and their named nodes stand over the same bytes.
#[cfg(feature = "tree_sitter")]
pub fn parse_differential(bytes: &[u8]) {
    if let Err(disagreement) = crate::grammar::parse_compare(bytes) {
        panic!("{disagreement}");
    }
}
/// The oracle `language_item` holds each native mirror of COMPILER_SPEC's Language items equal to, R-401.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LanguageItemOracle {
    /// The hand-written oracle, from the phase each native lands.
    HandWritten,
    /// The item's `std` body run by the interpreter, from P5: `integer_literal` and `float_literal` on every scalar,
    /// `widen`, `types.converts` and `types.subtype`.
    Interpreted,
}
/// No panic; the tree prints back to the input byte for byte, and a file that formats formats again to itself.
pub fn parse(bytes: &[u8]) {
    frontend::format::parse_target(bytes)
}

/// Each native mirror of a language item equals its hand-written oracle and, from P5, its interpreted `std` body,
/// R-401: `language_item_against` with each oracle that has landed, the hand-written one until P5.
pub fn language_item(bytes: &[u8]) {
    language_item_against(bytes, LanguageItemOracle::HandWritten)
}

/// Memo on, off and randomly evicted give the same type identities, constant bytes and diagnostics over the program
/// the input generates, R-071.
pub fn memo_identity(_bytes: &[u8]) {
    not_supported("P5")
}

/// Each native mirror of a language item, over the types and literals `bytes` generate, gives what `oracle` gives.
pub fn language_item_against(bytes: &[u8], oracle: LanguageItemOracle) {
    match oracle {
        LanguageItemOracle::HandWritten => language_item_hand_written(bytes),
        LanguageItemOracle::Interpreted => not_supported("P5"),
    }
}

/// Week 4's mirror against its hand-written oracle: the integer scalars' `from_integer_literal`, R-310. The first byte
/// picks the scalar, the second the sign and the value's form, a power of two moved by up to 7 from the third byte or
/// the next 16 bytes' value, little endian, so the bounds are met. With the second byte's top bit set the input is a
/// decimal float into `f32` and `f64`, `float_literal_hand_written`.
fn language_item_hand_written(bytes: &[u8]) {
    let byte = |index: usize| bytes.get(index).copied().unwrap_or(0);
    if byte(1) >> 7 == 1 {
        return float_literal_hand_written(byte(1) & 1 == 1, bytes.get(2..).unwrap_or_default());
    }
    let scalar = Scalar::INTEGERS[usize::from(byte(0)) % Scalar::INTEGERS.len()];
    let negative = byte(1) & 1 == 1;
    let magnitude = if byte(1) & 2 == 2 {
        let power = 1u128.checked_shl(u32::from(byte(2) % 128)).unwrap_or(0);
        let moved = u128::from(byte(1) >> 2 & 7);
        if byte(1) & 32 == 32 { power.wrapping_sub(moved) } else { power.wrapping_add(moved) }
    } else {
        let mut value = [0u8; 16];
        for (slot, byte) in value.iter_mut().zip(bytes.iter().skip(2)) {
            *slot = *byte;
        }
        u128::from_le_bytes(value)
    };
    let value = if negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) };
    let mirror = lang::integer_literal(scalar, value);
    let oracle = integer_literal_oracle(scalar, value.negative, magnitude);
    match (mirror, oracle) {
        (Ok(bits), Some(expected)) => assert_eq!(bits, expected, "{scalar} from {value}"),
        (Err(LiteralError::OutOfRange { minimum, maximum }), None) => {
            let (low, high) = integer_bounds_oracle(scalar);
            assert_eq!((minimum.to_string(), maximum.to_string()), (low, high), "{scalar}'s bounds");
        }
        (mirror, oracle) => panic!("{scalar} from {value}: the mirror gives {mirror:?}, the oracle {oracle:?}"),
    }
}

/// A decimal float's `from_float_literal`, R-262, against the standard library's own conversion of the same text: the
/// first two bytes are its exponent, reaching past both ends of `f64`, and each later one gives a digit, the first
/// alone before the point.
fn float_literal_hand_written(negative: bool, bytes: &[u8]) {
    let (exponent, digits) = bytes.split_at(bytes.len().min(2));
    let exponent = exponent.iter().fold(0i32, |value, byte| value << 8 | i32::from(*byte)) % 800 - 400;
    let digit = |byte: &u8| char::from(b'0' + byte % 10);
    let (first, rest) = digits.split_first().unwrap_or((&0, &[]));
    let fraction: String = if rest.is_empty() { "0".to_owned() } else { rest.iter().map(digit).collect() };
    let text = format!("{}.{fraction}e{exponent}", digit(first));
    let Ok(number) = Number::parse(text.as_bytes(), negative) else { panic!("{text} is a literal of R-262") };
    let signed = format!("{}{text}", if negative { "-" } else { "" });
    let narrow = signed.parse::<f32>().ok().filter(|value| value.is_finite()).map(|value| u64::from(value.to_bits()));
    let wide = signed.parse::<f64>().ok().filter(|value| value.is_finite()).map(f64::to_bits);
    assert_eq!(number.float(Scalar::F32).ok(), narrow, "{signed} into f32");
    assert_eq!(number.float(Scalar::F64).ok(), wide, "{signed} into f64");
}

/// The `macro_native` row of COMPILER_SPEC, Fuzzing, R-274, R-345: over the macros, compile time functions, inputs
/// and helper edits `bytes` generate, each macro's native code, compiled through nya IR and ORC, returns the tree the
/// interpreter returns, before and after each helper edit, and each hot compile time function tiered up gives the
/// interpreter's value and step count.
#[cfg(feature = "backend")]
pub fn macro_native(_bytes: &[u8]) {
    not_supported("P5")
}

/// Where `compile_time_check` runs compile time code, R-345.
#[cfg(feature = "backend")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    /// Every evaluation in the interpreter, the reference.
    Interpreted,
    /// As `nya check` runs it: macros native unless ungranted, R-274, and tier-up past the threshold.
    Native,
}

/// A fault `compile_time_check` plants in the first native compile time call, the differential's seam, R-345.
#[cfg(feature = "backend")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NativePlant {
    None,
    /// The call faults in a way the trap handler cannot classify.
    UnclassifiedFault,
    /// The call returns a result other than the interpreter's.
    ResultDiffers,
}

/// How one top level compile time evaluation, a macro use or a constant, ran.
#[cfg(feature = "backend")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Evaluation {
    /// The macro use as written, `io.println`, or the constant evaluated, `TOTAL`.
    pub name: String,
    /// The steps the interpreter charged to the evaluation's one step counter.
    pub interpreted_steps: u64,
    /// The steps native code charged to that counter, a native macro's or a tiered-up function's.
    pub native_steps: u64,
    /// Whether the native code it called came with the toolchain, read beside `std/`, not compiled for the project.
    pub shipped: bool,
    /// The calls rerun in the interpreter after a native fault the trap handler could not classify.
    pub reruns: u32,
    /// The native entries evicted after their result differed from the interpreter's.
    pub evictions: u32,
    /// The value or expansion it produced, printed as `nya query expand` prints a tree.
    pub result: String,
}

/// What `compile_time_check` gave: `nya check`'s exit code and every top level evaluation in source order.
#[cfg(feature = "backend")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CompileTimeCheck {
    pub exit_code: u8,
    pub evaluations: Vec<Evaluation>,
}

/// `nya check <path>` on `platform` with compile time code run as `tier` and `plant` planted, recording each top
/// level evaluation, R-274, R-345.
#[cfg(feature = "backend")]
pub fn compile_time_check(
    _platform: &harness::sim::Platform,
    _path: &std::path::Path,
    _tier: Tier,
    _plant: NativePlant,
) -> CompileTimeCheck {
    not_supported("P5")
}

/// The program `executors::program_generated` makes from the input's seed, its first 8 bytes little endian and zero
/// padded, terminates, and the interpreter and the LLVM `-O0` build give equal output
/// and the same first trap, every float compared by its canonical encoding, NaN-producing and subnormal inputs
/// included, R-042; the IR verifier runs after its lowering, R-347.
#[cfg(feature = "backend")]
pub fn interpret(_bytes: &[u8]) {
    not_supported("P3")
}

/// The most objects one `canonical_encoding` input's graph holds, and the most pointers one of them does.
const GRAPH_OBJECTS_MAX: usize = 8;
const GRAPH_POINTERS_MAX: usize = 4;

/// The allocations of a value the input describes: how many there are, then for each its pointers' targets and its
/// bytes, a missing byte zero. Any but the first may hold no byte.
fn value_graph_read(bytes: &[u8]) -> Vec<Object> {
    let mut input = bytes.iter().copied();
    let mut next = || input.next().unwrap_or(0);
    let count = usize::from(next()) % GRAPH_OBJECTS_MAX + 1;
    let mut objects: Vec<Object> = Vec::with_capacity(count);
    for object_index in 0..count {
        let pointers = usize::from(next()) % (GRAPH_POINTERS_MAX + 1);
        let plain = usize::from(next()) % 16 + usize::from(object_index == 0);
        // Each pointer's eight bytes, then the plain ones, some of them left unwritten.
        let mut object = Object::unwritten(pointers * 8 + plain);
        object.mark(0, pointers * 8, true);
        for index in 0..pointers {
            let target_object = usize::from(next()) % count;
            // Past its storage or before it too, R-327.
            let target = i64::from(next() as i8) as u64;
            object.pointers.push(Pointer { offset: index as u64 * 8, target, object: target_object as u32 });
        }
        for byte_index in pointers * 8..pointers * 8 + plain {
            object.bytes[byte_index] = next();
            object.mark(byte_index, byte_index + 1, next() % 4 != 0);
        }
        objects.push(object);
    }
    objects
}

/// A value graph the input describes and a copy with its allocations relabelled encode equally, R-289, and the graph
/// with one written byte changed does not. The relabelling turns the objects after the first by the input's first byte;
/// the rest is the graph.
pub fn canonical_encoding(bytes: &[u8]) {
    let (&turn, graph) = bytes.split_first().unwrap_or((&0, &[]));
    let turn = usize::from(turn);
    let mut objects = value_graph_read(graph);
    let count = objects.len();
    let encode = |objects: Vec<Object>| Value::new(objects).encode(|_| String::new());
    let relabel = |index: usize| if index == 0 { 0 } else { (index - 1 + turn) % (count - 1) + 1 };
    let mut relabelled = vec![Object::default(); count];
    for (index, object) in objects.iter().enumerate() {
        let mut object = object.clone();
        object.pointers.reverse();
        for pointer in &mut object.pointers {
            pointer.object = relabel(pointer.object as usize) as u32;
        }
        relabelled[relabel(index)] = object;
    }
    let encoded = encode(objects.clone());
    assert_eq!(encoded, encode(relabelled), "a relabelled graph encodes alike");
    let last = objects[0].bytes.len() - 1;
    objects[0].bytes[last] ^= 1;
    let changed = encode(objects.clone());
    assert_eq!(encoded != changed, objects[0].is_written(last, last + 1), "a written byte counts, padding never");
}

/// The program `generate_body::program_random` draws from the input's seed, its first 8 bytes little endian and zero
/// padded, ends in the interpreter as its model does: one value or trap after the same steps, with room for all of
/// them and with fewer, R-080.
pub fn interpret_body(bytes: &[u8]) {
    if let Err(difference) = program_check(&mut random_of(bytes)) {
        panic!("{difference}");
    }
}

/// How deep the scopes of one `memory` input nest.
const MEMORY_SCOPES_MAX: u32 = 32;

type KeptAnswer = Rows<(u8, u64)>;

/// The compiler's memory after each step of an input beside the `Vec`s that hold the same rows.
struct MemoryCase<'bytes> {
    choices: Choices<'bytes>,
    store: Arc<KeptStore>,
    answers: Vec<(KeptAnswer, Vec<u8>, Vec<u64>)>,
    owned: OwnedColumn<[u32; 3]>,
    owned_model: Vec<[u32; 3]>,
}

/// A column of a scope and the rows it must hold.
struct ModelledColumn<'scratch> {
    column: Column<'scratch, u64>,
    model: Vec<u64>,
}

/// Columns, owned columns and kept answers hold the rows a `Vec` does, whatever is opened, grown, kept and dropped in
/// whatever order, answers on another thread among them, and at the end no unit is taken.
pub fn memory(bytes: &[u8]) {
    static EXECUTOR: OnceLock<ThreadExecutor> = OnceLock::new();
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let memory = platform.memory;
    {
        let _entered = memory::current_replace(Some(&memory));
        let store = Arc::new(KeptStore::new(memory.clone(), 1));
        let mut case = MemoryCase {
            choices: Choices(bytes.iter()),
            store,
            answers: Vec::new(),
            owned: OwnedColumn::default(),
            owned_model: Vec::new(),
        };
        while !case.choices.0.as_slice().is_empty() {
            scratch_with(|scratch| {
                let mut outer = ModelledColumn { column: scratch.column(1), model: Vec::new() };
                case.scope_run(scratch, &mut outer, 0);
            });
        }
        let executor = EXECUTOR.get_or_init(|| ThreadExecutor::new(2));
        let dropped = jobs::map(
            executor,
            case.answers,
            Arc::new(|(answer, bytes, words): (KeptAnswer, Vec<u8>, Vec<u64>)| {
                assert_eq!(answer.columns(), (&bytes[..], &words[..]));
            }),
        );
        assert!(dropped.iter().all(Result::is_ok), "a job found another answer: {dropped:?}");
    }
    // The next scope of this thread works in another memory and gives back what this one's kept.
    let _entered = memory::current_replace(Some(&Memory::new(Box::new(memory::Unlimited))));
    scratch_with(|_| ());
    assert_eq!(memory.counts().units_taken, 0, "every unit is given back");
}

impl MemoryCase<'_> {
    fn count(&mut self) -> usize {
        let count = self.choices.below(256);
        count * [1, 1, 1, 64][self.choices.below(4)]
    }

    /// Runs steps until the input ends the scope: on its column, on the column of the scope around it and on what lives
    /// longer than both.
    fn scope_run(&mut self, scratch: Scratch<'_>, outer: &mut ModelledColumn<'_>, depth: u32) {
        let mut own = ModelledColumn { column: scratch.column(self.choices.below(9)), model: Vec::new() };
        while !self.choices.0.as_slice().is_empty() {
            match self.choices.below(9) {
                0 => own.push_many(self.count()),
                1 => outer.push_many(self.count()),
                2 => own.shorten(self.count()),
                3 if depth < MEMORY_SCOPES_MAX => scratch.scope(|inner| self.scope_run(inner, &mut own, depth + 1)),
                4 => self.answer_append(),
                5 if !self.answers.is_empty() => {
                    let index = self.choices.below(256) % self.answers.len();
                    let kept = self.answers.swap_remove(index);
                    self.answers.push(kept.clone());
                    assert!(kept.0 == self.answers.last().expect("one was pushed").0);
                }
                6 if !self.answers.is_empty() => {
                    let index = self.choices.below(256) % self.answers.len();
                    self.answers.swap_remove(index);
                }
                7 => {
                    let mark = u32::try_from(self.owned.len()).expect("an owned column holds at most u32::MAX rows");
                    let rows = vec![[mark; 3]; self.count()];
                    self.owned.extend_from_slice(&rows);
                    self.owned_model.extend_from_slice(&rows);
                }
                _ => break,
            }
            own.check();
            outer.check();
        }
        assert_eq!(*self.owned, *self.owned_model);
        for (answer, bytes, words) in &self.answers {
            assert_eq!(answer.columns(), (&bytes[..], &words[..]));
        }
    }

    fn answer_append(&mut self) {
        let mark = self.answers.len() as u64;
        let bytes = vec![mark.to_le_bytes()[0]; self.count()];
        let words = vec![mark; self.count()];
        let life = [Life::File, Life::Declaration, Life::Session][self.choices.below(3)];
        self.answers.push((self.store.append(life, (&bytes[..], &words[..])), bytes, words));
    }
}

impl ModelledColumn<'_> {
    fn push_many(&mut self, count: usize) {
        for _ in 0..count {
            let row = self.model.len() as u64 ^ (count as u64) << 32;
            self.column.push(row);
            self.model.push(row);
        }
    }

    fn shorten(&mut self, count: usize) {
        self.column.truncate(count);
        self.model.truncate(count);
    }

    fn check(&self) {
        assert_eq!(*self.column, *self.model);
    }
}

/// The generator an input's first 8 bytes seed, little endian and zero padded.
fn random_of(bytes: &[u8]) -> Random {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    Random::from_seed(Seed(u64::from_le_bytes(seed)))
}

/// How many threads serialize one value at once.
const SERIALIZER_THREADS: usize = 8;

/// A constant's value graph the input describes, with cycles, interior pointers, padding and every scalar, serializes
/// into read-only data that loads back equal, byte-equal at 1 and 8 threads, R-290.
pub fn serialize_constant(bytes: &[u8]) {
    static EXECUTOR: OnceLock<ThreadExecutor> = OnceLock::new();
    let value = Arc::new(Value::new(value_graph_read(bytes)));
    let data = value_serialize(&value);
    data_loads_back(&value, &data);
    let executor = EXECUTOR.get_or_init(|| ThreadExecutor::new(SERIALIZER_THREADS));
    let values = vec![Arc::clone(&value); SERIALIZER_THREADS];
    let serialize = Arc::new(|value: Arc<Value>| value_serialize(&value));
    for serialized in jobs::map(executor, values, serialize) {
        let serialized = serialized.unwrap_or_else(|panic| panic!("a job failed: {panic:?}"));
        assert_eq!(serialized, data, "every thread serializes the value alike");
    }
}

fn value_serialize(value: &Value) -> ConstantData {
    ConstantData::new(value, 16, |_| panic!("the graph holds no function"))
}

/// Where an allocation of a value lies in its data.
#[derive(Clone, Copy, PartialEq, Debug)]
struct DataPlace {
    block: usize,
    offset: usize,
}

/// Follows every pointer of the value beside the relocation that stands for it: each allocation lies at one place of
/// the data, its bytes are there, and no relocation stands where the value has no pointer.
fn data_loads_back(value: &Value, data: &ConstantData) {
    let objects = value.objects();
    let mut places: Vec<Option<DataPlace>> = vec![None; objects.len()];
    places[0] = Some(DataPlace { block: data.blocks.len() - 1, offset: 0 });
    let mut waiting = vec![0];
    let mut relocations_met = 0;
    while let Some(object_index) = waiting.pop() {
        let object = &objects[object_index];
        let place = places[object_index].expect("a waiting allocation has its place");
        let block = &data.blocks[place.block];
        let mut expected = object.bytes.clone();
        for pointer in &object.pointers {
            let target_index = pointer.object as usize;
            let slot = pointer.offset as usize;
            if objects[target_index].bytes.is_empty() {
                expected[slot..slot + 8].copy_from_slice(&EMPTY_ADDRESS.wrapping_add(pointer.target).to_le_bytes());
                continue;
            }
            let target = relocation_target(data, place, slot, pointer);
            relocations_met += 1;
            match places[target_index] {
                Some(known) => assert_eq!(known, target, "an allocation lies at one place"),
                None => {
                    places[target_index] = Some(target);
                    waiting.push(target_index);
                }
            }
        }
        let loaded = &data.block_bytes(block)[place.offset..place.offset + object.bytes.len()];
        assert_eq!(loaded, expected, "an allocation loads back with its bytes, an unwritten one zero");
    }
    assert_eq!(relocations_met, data.relocations.len(), "each relocation stands for a pointer");
}

/// Where the allocation starts that a pointer points into, read from the pointer's relocation.
fn relocation_target(data: &ConstantData, holder: DataPlace, slot: usize, pointer: &Pointer) -> DataPlace {
    let relocations = data.block_relocations(&data.blocks[holder.block]);
    let offset = (holder.offset + slot) as u32;
    let relocation = relocations.iter().find(|relocation| relocation.offset == offset);
    let relocation = relocation.expect("a pointer has a relocation at its bytes");
    let block = match relocation.target {
        DataTarget::Block(block) => block as usize,
        DataTarget::Itself => holder.block,
        DataTarget::Function(_) => panic!("the graph holds no function"),
    };
    DataPlace { block, offset: relocation.addend.wrapping_sub(pointer.target as i64) as usize }
}

/// The oracle of `from_integer_literal`, written apart from the mirror over Rust's own integer conversions: the
/// value's bits in the scalar's width, or `None` when it does not fit.
pub(crate) fn integer_literal_oracle(scalar: Scalar, negative: bool, magnitude: u128) -> Option<u128> {
    let signed: Option<i128> = if negative {
        if magnitude == 1 << 127 { Some(i128::MIN) } else { i128::try_from(magnitude).ok().map(|value| -value) }
    } else {
        i128::try_from(magnitude).ok()
    };
    let unsigned = (!negative).then_some(magnitude);
    match scalar {
        Scalar::U8 => unsigned.and_then(|value| u8::try_from(value).ok()).map(u128::from),
        Scalar::U16 => unsigned.and_then(|value| u16::try_from(value).ok()).map(u128::from),
        Scalar::U32 => unsigned.and_then(|value| u32::try_from(value).ok()).map(u128::from),
        Scalar::U64 => unsigned.and_then(|value| u64::try_from(value).ok()).map(u128::from),
        Scalar::U128 => unsigned,
        Scalar::S8 => signed.and_then(|value| i8::try_from(value).ok()).map(|value| u128::from(value as u8)),
        Scalar::S16 => signed.and_then(|value| i16::try_from(value).ok()).map(|value| u128::from(value as u16)),
        Scalar::S32 => signed.and_then(|value| i32::try_from(value).ok()).map(|value| u128::from(value as u32)),
        Scalar::S64 => signed.and_then(|value| i64::try_from(value).ok()).map(|value| u128::from(value as u64)),
        Scalar::S128 => signed.map(|value| value as u128),
        Scalar::B1 | Scalar::B8 | Scalar::F32 | Scalar::F64 => None,
    }
}

/// The scalar's bounds as Rust writes them.
fn integer_bounds_oracle(scalar: Scalar) -> (String, String) {
    let pair = |low: &dyn ToString, high: &dyn ToString| (low.to_string(), high.to_string());
    match scalar {
        Scalar::U8 => pair(&u8::MIN, &u8::MAX),
        Scalar::U16 => pair(&u16::MIN, &u16::MAX),
        Scalar::U32 => pair(&u32::MIN, &u32::MAX),
        Scalar::U64 => pair(&u64::MIN, &u64::MAX),
        Scalar::U128 => pair(&u128::MIN, &u128::MAX),
        Scalar::S8 => pair(&i8::MIN, &i8::MAX),
        Scalar::S16 => pair(&i16::MIN, &i16::MAX),
        Scalar::S32 => pair(&i32::MIN, &i32::MAX),
        Scalar::S64 => pair(&i64::MIN, &i64::MAX),
        Scalar::S128 => pair(&i128::MIN, &i128::MAX),
        Scalar::B1 | Scalar::B8 | Scalar::F32 | Scalar::F64 => pair(&0, &0),
    }
}

pub(crate) const CHECK_PATH: &str = "/project/main.nl";

pub(crate) const CHECK_STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
pub(crate) const CHECK_LIBRARY_PATH: &str = "/toolchain";

/// A module beside the checked file, `parts`, which imports it back: an input that names it checks names across files.
pub(crate) const CHECK_PARTS: (&str, &str) = (
    "/project/parts.nl",
    "scope parts;\nconst main := scope \"main\";\npub const Side := struct { width: u32; };\n\
     pub const Side.LIMIT: u32 = 4;\npub const area := fn(side: Side) -> u32 { return side.width + Side.LIMIT; };\n\
     pub const back := main.back;\nconst hidden := 1;\n",
);

/// Lets a later phase's not supported yet unwind quietly to the target that catches it, every other panic still
/// reaching the hook before it, libFuzzer's, which aborts: a wrapper whose target catches `NotSupported` calls this
/// from its `init`, since libFuzzer's hook aborts before any `catch_unwind` sees the panic.
pub fn not_supported_unwinds() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !info.payload().is::<NotSupported>() {
            previous(info);
        }
    }));
}

thread_local! {
    /// Whether this thread is inside `supported_run`, whose `NotSupported` panics are no finding.
    static SUPPORTED_RUN: Cell<bool> = const { Cell::new(false) };
}

/// What `work` gives, `None` when it reached what a later phase brings, `NotSupported`; any other panic goes on, and
/// ends the run. libFuzzer's panic hook aborts before a panic
/// unwinds, so the hook standing at the first call is kept from this function's `NotSupported` ones: caught alone, they
/// would end the fuzzer at the first input a later phase reads.
pub fn supported_run<Output>(work: impl FnOnce() -> Output) -> Option<Output> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if !(SUPPORTED_RUN.get() && panic.payload().is::<NotSupported>()) {
                previous(panic);
            }
        }));
    });
    let outer = SUPPORTED_RUN.replace(true);
    let ran = std::panic::catch_unwind(AssertUnwindSafe(work));
    SUPPORTED_RUN.set(outer);
    match ran {
        Ok(output) => Some(output),
        Err(payload) if payload.is::<NotSupported>() => None,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Whether every operator chain of a declaration folded into a tree.
fn chains_fold(folded: &FoldedChains) -> bool {
    folded.chains.iter().chain(&folded.entries).all(|chain| chain.root.is_some())
}

/// The layout of a program whose toolchain stands at `CHECK_LIBRARY_PATH`.
pub(crate) fn check_layout() -> Layout {
    Layout { library: Library::of_scopes(CHECK_LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") }
}

/// The input as `CHECK_PATH` beside the files of the checkout's `std/` it reaches, loaded.
pub(crate) fn input_load(bytes: &[u8]) -> loader::Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in std_reached(&[bytes]) {
        platform
            .files
            .write(&Path::new(CHECK_LIBRARY_PATH).join(path), text)
            .expect("the simulated file system writes");
    }
    platform.files.write(Path::new(CHECK_PARTS.0), CHECK_PARTS.1.as_bytes()).expect("the simulated file system writes");
    platform.files.write(Path::new(CHECK_PATH), bytes).expect("the simulated file system writes");
    loader::load(&platform, &SimulatedExecutor::new(Seed(0)), check_layout(), Path::new(CHECK_PATH), SHADER_COMPILER)
}

/// What one `check` input reached: the declarations of its file, none when the file did not parse, those of them whose
/// diagnostics and lowering were judged, no part waiting for a later phase, and the functions among those that lowered.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct CheckReach {
    pub declarations: u32,
    pub judged: u32,
    pub lowered: u32,
}

/// The checker over the input as a file beside the checkout's `std/`: no panic but a later phase's not supported
/// yet, which leaves out the declaration that reached it and no other; every diagnostic points inside the files it
/// names and one with an edit has a help, R-140; a program without one has every row of its bodies; and every function
/// that checks clean lowers, a file's and the program's instances each to one module the IR verifier, LLVM's verifier
/// and code generation accept.
pub fn check(bytes: &[u8]) {
    check_reach_from(bytes, Database::function_input);
}

/// `check`, telling what it reached, so a driver sees that its inputs are judged and not passed over. It reads the
/// lowering's inputs through `function_input`, `Database::function_input` but where a test plants a missing one.
pub fn check_reach_from(
    bytes: &[u8],
    function_input: fn(&Database, Declaration) -> Option<FunctionInput>,
) -> CheckReach {
    // An import of what P5 brings, a package or a directory, ends the load.
    kept_run("check", bytes, |loaded| {
        loaded.map_or_else(CheckReach::default, |loaded| loaded_check(loaded, function_input))
    })
}

/// Whether what the compiler names as the reason that a function has no input is reported. Its own signature, the error
/// type from nowhere and a constant without a value are no reason here, since what is asked of a function before holds
/// that it has none of them.
fn missing_is_said(database: &Database, missing: Option<InputMissing>) -> bool {
    match missing {
        Some(InputMissing::InError(named)) => error_is_said(database, named),
        Some(InputMissing::Size(held)) => {
            held.as_declared(database).is_some_and(|(named, _)| !database.declaration_diagnostics(named).is_empty())
        }
        Some(
            InputMissing::NotLowered | InputMissing::ErrorType | InputMissing::Constant(_) | InputMissing::Inlined(_),
        )
        | None => false,
    }
}

/// Whether the check of the file that holds a declaration in error gives each error of its signature.
fn error_is_said(database: &Database, named: Declaration) -> bool {
    let signature = database.declaration_signature(named);
    let (given, _) = database.file_check(named.file(database));
    let is_given = |own: &Diagnostic| given.iter().any(|it| it.code == own.code && it.message == own.message);
    !given.is_empty() && signature.diagnostics.iter().all(is_given)
}

/// `check_reach_from` over the loaded program of the input.
fn loaded_check(
    loaded: &loader::Loaded,
    function_input: fn(&Database, Declaration) -> Option<FunctionInput>,
) -> CheckReach {
    let database = &loaded.database;
    let found = database.files().iter().copied().find(|&file| database.path(file) == Path::new(CHECK_PATH));
    let file = found.expect("the load holds its root");
    let beside = database.files().iter().copied().find(|&file| database.path(file) == Path::new(CHECK_PARTS.0));
    let diagnostics_check = |file: SourceFile, diagnostics: &[Diagnostic]| {
        for diagnostic in diagnostics {
            let labels = diagnostic.labels.iter().map(|label| label.span);
            for span in labels.chain(diagnostic.edits.iter().map(|edit| edit.span)) {
                let length = database.text(database.diagnostic_file(file, span.file)).bytes().len() as u32;
                assert!(span.start <= span.end, "a span ends before it starts: {diagnostic:?}");
                assert!(span.end <= length, "a span leaves its file: {diagnostic:?}");
            }
            let has_help = diagnostic.notes.iter().any(|note| note.kind == NoteKind::Help);
            assert!(diagnostic.edits.is_empty() || has_help, "an edit without a help: {diagnostic:?}");
        }
    };
    let load_diagnostics = loaded.diagnostics(file);
    diagnostics_check(file, &load_diagnostics);
    let summary = database.file_summary(file);
    if summary.diagnostics.iter().any(|diagnostic| diagnostic.severity == Severity::Error) {
        let lowered = summary.declarations.iter().any(|&declaration| function_input(database, declaration).is_some());
        assert!(!lowered, "a file that did not parse lowers no function");
        return CheckReach::default();
    }
    let declarations = database.declarations(file);
    let mut reported = !loaded.imports_reported().is_empty();
    for file in [Some(file), beside].into_iter().flatten() {
        match supported_run(|| database.file_check_diagnostics(file)) {
            Some(diagnostics) => {
                diagnostics_check(file, &diagnostics);
                reported |= !diagnostics.is_empty();
            }
            None => reported = true,
        }
    }
    if !reported {
        // A body may be silent over what another file has in error, which that file must report.
        let judged = supported_run(|| {
            for instance in database.bodies_in_error() {
                let declaration = instance.declaration(database);
                let name = database.declaration_key(declaration).name;
                let is_said = database.error_origin(declaration).is_some_and(|named| error_is_said(database, named));
                assert!(is_said, "the body of `{name}` is in error and nothing says so");
            }
        });
        reported = judged.is_none();
    }
    // The two marks decide what a build never asks, so each must say what its query would have given. Asked
    // after the file's check.
    for placed in database.declarations_placed(file) {
        let declaration = placed.declaration;
        if let Some(folded) = supported_run(|| database.expression_fold(declaration)) {
            let name = database.declaration_key(declaration).name;
            let holds_chain = !(folded.chains.is_empty() && folded.entries.is_empty());
            assert_eq!(placed.has_chains, holds_chain, "`{name}` is marked by whether it holds an operator chain");
            // The check of a body says nothing of a chain without a tree, so another report must stand for it.
            assert!(chains_fold(&folded) || reported, "`{name}` holds a chain that does not fold and nothing says so");
        }
        if placed.is_bodiless
            && let Some(body) = supported_run(|| database.body_check(declaration))
        {
            // One whose signature needs itself is refused as any other declaration is.
            let is_empty = *body == CheckedBody::default();
            assert!(is_empty || body.is_cyclic, "a function marked as one without a body checks as one: {body:?}");
        }
    }
    // What uses a function, a type or an import in error has no input, so where one stands, none is due; a type's own
    // check says whether it has a layout, R-198, R-330.
    let signatures_sound = load_diagnostics.is_empty()
        && declarations.iter().all(|&declaration| {
            let Some(signature) = supported_run(|| database.declaration_signature(declaration)) else { return true };
            match signature.kind {
                SignatureKind::Error => false,
                SignatureKind::Struct(_) | SignatureKind::Union(_) | SignatureKind::Enum(_) => {
                    supported_run(|| database.declaration_diagnostics(declaration))
                        .is_some_and(|found| found.is_empty())
                }
                _ => signature.diagnostics.is_empty(),
            }
        });
    let without_value = |file: SourceFile| {
        let mut constants = database.declarations(file).into_iter().filter(|&declaration| {
            supported_run(|| database.declaration_signature(declaration).constant().is_some()).unwrap_or(false)
        });
        constants.any(|constant| {
            let value = supported_run(|| database.constant_value(Instance::of(database, constant)));
            value.is_none_or(|evaluation| evaluation.outcome.is_err())
        })
    };
    let lacks_value = [Some(file), beside].into_iter().flatten().any(without_value);
    let mut reach = CheckReach::default();
    let mut inputs = Vec::new();
    for &declaration in &declarations {
        let waits = supported_run(|| database.body_check(declaration).waits_for.is_some()).unwrap_or(true);
        // One of a cycle's declarations reports it, R-198, and none of them lowers.
        let is_cyclic = supported_run(|| database.body_check(declaration).is_cyclic).unwrap_or(false);
        let judged = supported_run(|| {
            let mut diagnostics = database.declaration_diagnostics(declaration);
            diagnostics.extend(database.duplicate_diagnostic(declaration));
            diagnostics_check(file, &diagnostics);
            let input = function_input(database, declaration);
            let signature = database.declaration_signature(declaration);
            let is_defined =
                signature.function().is_some_and(|function| function.implementation == Implementation::Body);
            // A function with compile time parameters lowers as its instances alone, R-051.
            let is_template = !signature.parameters.is_empty();
            // The constant's own file reports that it has no value, or the program waits for a later phase, and what
            // reads it says nothing.
            let has_values =
                !is_defined || is_template || database.body_constants_have_values(&database.body_check(declaration));
            let is_said = has_values || reported || database.phase_awaited().is_some();
            assert!(is_said, "a function reads a constant without a value and nothing says so");
            // Nor does a function that counts by such a constant, `u8[N]`, whose body is in error for it alone.
            let is_silent = lacks_value && !database.body_check(declaration).is_clean();
            // Nothing names a function within a `const _`, and a body in error says what of its constants is. A chain
            // that does not fold is the file's error and none of the declaration's; the marks above hold it reported.
            let is_due = is_defined
                && !is_template
                && signatures_sound
                && diagnostics.is_empty()
                && chains_fold(&database.expression_fold(declaration))
                && !waits
                && !is_cyclic
                && has_values
                && !is_silent
                && declaration.owner(database).is_none()
                && database.declaration_key(declaration).name != "_";
            // What uses a declaration that is in error in another file says nothing itself, so the compiler names it.
            if input.is_none() && is_due {
                let missing = database.function_input_missing(declaration);
                let name = database.declaration_key(declaration).name;
                assert!(missing_is_said(database, missing), "`{name}` checked and has no input to lower: {missing:?}");
            }
            #[cfg(feature = "backend")]
            backend::lower::module_lower("check", input.as_slice(), None);
            input
        })
        .filter(|_| !waits);
        reach.declarations += 1;
        if let Some(input) = judged {
            reach.judged += 1;
            reach.lowered += u32::from(input.is_some());
            inputs.extend(input);
        }
    }
    #[cfg(feature = "backend")]
    {
        let of_beside = beside.and_then(|file| {
            let declarations = database.declarations(file).into_iter();
            supported_run(|| {
                declarations.filter_map(|declaration| function_input(database, declaration)).collect::<Vec<_>>()
            })
        });
        let of_instances = supported_run(|| {
            let instances = database.program_instances();
            instances.reached.iter().filter_map(|&(_, instance)| database.instance_input(instance)).collect::<Vec<_>>()
        });
        let modules = [Some(inputs), of_beside, of_instances].into_iter().flatten();
        let modules = modules.map(|inputs| Arc::new(backend::lower::module_lower("check", &inputs, None))).collect();
        modules_verify(modules, &target_options(&TARGETS[0]), "a function that checked");
    }
    reach
}

/// The names an input's queries ask about, spread over the file: each use's references walk the whole program.
const QUERY_NAMES_MAX: usize = 8;

/// The queries of R-340 over the input as a file beside the checkout's `std/`: no panic but a later phase's not
/// supported yet; every span lies in its file; a type or a name found at a place holds that place; and a name's use is
/// among its declaration's references.
pub fn query(bytes: &[u8]) {
    kept_run("query", bytes, |loaded| loaded.and_then(|loaded| supported_run(|| query_run(loaded, bytes))));
}

fn query_run(loaded: &loader::Loaded, bytes: &[u8]) {
    let database = &loaded.database;
    let Some(file) = database.file(Path::new(CHECK_PATH)) else { return };
    let within = |location: query::Location| {
        let length = database.text(location.file).bytes().len() as u32;
        assert!(location.start <= location.end, "{location:?} ends before it starts");
        assert!(location.end <= length, "{location:?} leaves its file");
    };
    let mut places = Vec::new();
    for offset in 0..=bytes.len() as u32 {
        if let Some(found) = query::type_at(database, file, offset) {
            within(found.location);
            let held = found.location.file == file && (found.location.start..found.location.end).contains(&offset);
            assert!(held, "{found:?} does not hold {offset}");
        }
        if let Some(query::TargetAnswer { target, location }) = query::target_at(database, file, offset) {
            within(location);
            assert!((location.start..location.end).contains(&offset), "{location:?} does not hold {offset}");
            if places.last() != Some(&(target, location)) {
                places.push((target, location));
            }
        }
    }
    for &(target, location) in places.iter().step_by(places.len().div_ceil(QUERY_NAMES_MAX).max(1)) {
        let Some(declared) = query::definition(database, target) else { panic!("{target:?} is declared nowhere") };
        within(declared);
        let uses = query::references(database, target);
        uses.iter().copied().for_each(within);
        assert!(declared == location || uses.contains(&location), "{location:?} is no use of {target:?}");
    }
}

const LANGUAGE_SERVER_URI: &str = "file:///project/main.nl";

/// The places of the last text a session asks about, as shares of its length.
const LANGUAGE_SERVER_PLACES: [[usize; 2]; 3] = [[1, 3], [1, 2], [4, 5]];

/// An edited document answers as a fresh one, R-081: the first byte splits the rest into a document's text before and
/// after an edit, invalid UTF-8 replaced, since a client sends text. A session that opens the first and changes it by
/// the ranged change between them publishes, formats, lists symbols, gives hints, renames and offers edits as one that
/// opens the second; no job panics; and the formatting's edits give `nya format`'s text.
pub fn language_server(bytes: &[u8]) {
    let Some((&split, rest)) = bytes.split_first() else { return };
    let (before, after) = rest.split_at(usize::from(split) * rest.len() / usize::from(u8::MAX));
    language_server_edits(&[String::from_utf8_lossy(before), String::from_utf8_lossy(after)], Seed(u64::from(split)))
}

/// `language_server`'s property over a document's texts in turn, its jobs in the order `seed` draws.
pub fn language_server_edits<Text: AsRef<str>>(texts: &[Text], seed: Seed) {
    let Some(last) = texts.last().map(AsRef::as_ref) else { return };
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    // A text with an import of a later phase, which the server reports, brings no file of `std/` along.
    let imported = texts.iter().filter_map(|text| supported_run(|| std_reached(&[text.as_ref().as_bytes()])));
    for (path, text) in std_reached(&[]).into_iter().chain(imported.flatten()) {
        platform
            .files
            .write(&Path::new(SESSION_LIBRARY_PATH).join(path), text)
            .expect("the simulated file system writes");
    }
    let answers = |texts: &[&str]| {
        let mut script = Script::new();
        script.open(LANGUAGE_SERVER_URI, 1, texts[0]);
        for (version, pair) in (2..).zip(texts.windows(2)) {
            script.edit(LANGUAGE_SERVER_URI, version, pair[0], pair[1]);
        }
        let requests = [
            script.formatting(LANGUAGE_SERVER_URI),
            script.symbols(LANGUAGE_SERVER_URI),
            script.actions(LANGUAGE_SERVER_URI),
            script.hints(LANGUAGE_SERVER_URI),
        ];
        let places = LANGUAGE_SERVER_PLACES.map(|[numerator, denominator]| {
            let near = last.len() * numerator / denominator;
            let place = last.floor_char_boundary(near);
            let [hover, completion, definition, references] = script.place(LANGUAGE_SERVER_URI, last, place);
            let help = script.signature_help(LANGUAGE_SERVER_URI, last, place);
            let renamed = script.rename(document_place(LANGUAGE_SERVER_URI, last, place), "renamed_by_the_session");
            [hover, completion, definition, references, help, renamed]
        });
        let tokens = script.semantic_tokens(LANGUAGE_SERVER_URI);
        let transcript = script.run(&platform, seed);
        transcript.crash_free();
        let published: Vec<_> = transcript.publishes().filter(|params| params["uri"] == LANGUAGE_SERVER_URI).collect();
        assert_eq!(published.len(), texts.len(), "one publish a version: {published:?}");
        assert_eq!(published[texts.len() - 1]["version"], texts.len(), "the last publish is the last version's");
        // A place in a declaration of a later phase refuses with its name, the same after an edit as after an open.
        let response = |id| transcript.response(id).cloned().map_err(str::to_owned);
        let placed = (places.map(|ids| ids.map(response)), response(tokens));
        (transcript.diagnostics(LANGUAGE_SERVER_URI), requests.map(|id| transcript.result(id).clone()), placed)
    };
    let texts: Vec<&str> = texts.iter().map(AsRef::as_ref).collect();
    let edited = answers(&texts);
    assert_eq!(edited, answers(&[last]), "the edited document's answers are the fresh one's");
    let formatted = match frontend::format::format(last.as_bytes(), FileId(0), "main") {
        Ok(formatted) => String::from_utf8_lossy(&formatted).into_owned(),
        Err(_) => last.to_owned(),
    };
    assert_eq!(edits_apply(last, &edited.1[0]), formatted, "the formatting's edits give the formatter's text");
}

/// The expansion of the input as a file beside the checkout's `std/`: no panic but a later phase's not supported yet,
/// and what `evaluate::expand_compare` holds.
pub fn expand(bytes: &[u8]) {
    kept_run("expand", bytes, |loaded| {
        let compared = loaded.and_then(|loaded| supported_run(|| evaluate::expand_loaded_compare(loaded, bytes)));
        if let Some(Err(broken)) = compared {
            panic!("{broken}");
        }
    });
}

/// No panic; the module the input's seed generates verifies, and LLVM's verifier and code generation accept it, giving
/// one object, and so do its functions in two files, as `release` builds them for the host. The input's first 8 bytes
/// are the generator's seed, little endian and zero padded, the ninth its function count and, by its top bit, whether
/// the functions have more than one block, and the tenth the row of the target table, R-012, code is generated for.
#[cfg(feature = "backend")]
pub fn codegen(bytes: &[u8]) {
    let function_count = u64::from(bytes.get(8).copied().unwrap_or(0) % CODEGEN_FUNCTIONS_MAX + 1);
    let generate = if bytes.get(8).is_some_and(|byte| byte >> 7 == 1) { module_random_blocks } else { module_random };
    let module = generate(&mut random_of(bytes), "generated", function_count);
    let target = &TARGETS[usize::from(bytes.get(9).copied().unwrap_or(0)) % TARGETS.len()];
    let release = CodegenOptions { verify: true, ..CodegenOptions::release() };
    modules_verify(module_halves(&module).into(), &release, "generated IR in two files at `-O2`");
    modules_verify(vec![Arc::new(module)], &target_options(target), "generated IR");
}

/// A build for `target` as `debug` makes it, LLVM's verifier on.
#[cfg(feature = "backend")]
fn target_options(target: &Target) -> CodegenOptions {
    CodegenOptions { target: target.options(), verify: true, ..CodegenOptions::host() }
}

/// Generates the objects of every module with nya's IR verifier and LLVM's on, panicking on the first module either
/// refuses and on any count but one object per module, or per part of a module past `MODULE_FUNCTIONS_MAX` functions,
/// beside the one that holds the trap report.
#[cfg(feature = "backend")]
fn modules_verify(modules: Vec<Arc<Module>>, options: &CodegenOptions, source: &str) {
    let parts = |module: &Arc<Module>| module.functions.len().div_ceil(MODULE_FUNCTIONS_MAX).max(1);
    let count: usize = modules.iter().map(parts).sum();
    let results = modules_generate(&ThreadExecutor::new(1), modules, options);
    let mut generated = 0;
    for result in results {
        match result {
            Ok(object) => generated += usize::from(object.name != REPORT_OBJECT),
            Err(error) => panic!("code generation for {} failed on {source}: {error}", options.target.triple),
        }
    }
    assert_eq!(generated, count, "one object for every module or part of a split one of {source}");
}

/// No panic; the shader the input's seed generates compiles in both forms, twice to the same words, and naga reads the
/// form WGSL has and finds it valid. The input's first 8 bytes are the generator's seed, little endian and zero padded,
/// the ninth how deep its regions nest and, by its top bit, whether it holds rows that trap.
#[cfg(feature = "backend")]
pub fn shader(bytes: &[u8]) {
    let shape = bytes.get(8).copied().unwrap_or(0);
    let mut random = random_of(bytes);
    let shader = shader_random(&mut random, "generated", shape >> 7 == 1, u32::from(shape & 0x7f) % (DEPTH_MAX + 1));
    for form in [Form::Combined, Form::Separate] {
        let code = shader_generate(&shader, form).unwrap_or_else(|error| panic!("a generated shader fails: {error}"));
        assert_eq!(shader_generate(&shader, form).as_ref(), Ok(&code), "one shader compiles to two modules");
        if form == Form::Separate
            && let Err(rule) = naga_accepts(&code.bytes())
        {
            panic!("naga refuses a generated shader: {rule}");
        }
    }
}
/// No panic; the C header the input's seed generates, cut short where the ninth byte says so, binds twice to the same
/// files under two schedules, and each `.ni` parses without a diagnostic and is formatted. The first 8 bytes are the
/// seed, little endian and zero padded.
#[cfg(feature = "backend")]
pub fn bind(bytes: &[u8]) {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let seed = u64::from_le_bytes(seed);
    let mut header = header_random(&mut Random::from_seed(Seed(seed)));
    let cut = usize::from(bytes.get(8).copied().unwrap_or(0));
    if cut != 0 {
        header.truncate(header.len() * cut / 256);
    }
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let path = Path::new("/project/generated.h");
    platform.files.write(path, header.as_bytes()).unwrap_or_else(|error| panic!("the header is written: {error}"));
    let [first, second] = [seed, !seed].map(|schedule| {
        header_bind(&platform, &SimulatedExecutor::new(Seed(schedule)), path)
            .unwrap_or_else(|error| panic!("the header has a name: {error}"))
    });
    assert_eq!(first, second, "two schedules bind alike:\n{header}");
    assert!(cut != 0 || !first.interfaces.is_empty(), "a whole header binds: {:?}\n{header}", first.diagnostics);
    for interface in first.interfaces.iter().filter(|interface| interface.file_name.ends_with(INTERFACE_EXTENSION)) {
        let tree = frontend::syntax::parse(interface.text.as_bytes(), FileId(0), "generated");
        assert!(tree.diagnostics.is_empty(), "{:?}\n{}", tree.diagnostics, interface.text);
        let formatted = frontend::format::format(interface.text.as_bytes(), FileId(0), "generated");
        assert_eq!(formatted.as_deref(), Ok(interface.text.as_bytes()), "the interface is formatted");
    }
}
/// What ended a run of the `interpret` target's differential.
#[cfg(feature = "backend")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DifferentialFinding {
    /// The IR verifier rejected the lowered IR, so no executor ran.
    Verifier(VerifyError),
    /// The executors ran and their results differ; what each gave.
    Mismatch(String),
}

/// The `interpret` target's differential over one program: `source` checked and lowered, `planted` applied to the nya
/// IR of its function `result`, the one the differential runs and no other, the IR verifier run over it, then
/// `result`, taking nothing and returning a scalar, run by the interpreter and by LLVM's `-O0` and `-O2` code, the
/// results compared by canonical encoding, R-042, R-347.
#[cfg(feature = "backend")]
pub fn interpret_source(_source: &[u8], _planted: Option<LoweringBug>) -> Result<(), DifferentialFinding> {
    not_supported("P3")
}

/// The `codegen` target's path over a planted module: the module the input's seed generates, as `codegen` reads it,
/// `planted` applied to its first function, `generated.f0`, then code generation with the IR verifier on, so a bug is
/// `CodegenError::Invalid` before LLVM sees the module, R-347. `planted` is `TerminatorDropped`, the one bug every
/// generated function has a site for.
#[cfg(feature = "backend")]
pub fn codegen_planted(_bytes: &[u8], _planted: LoweringBug) -> Result<(), CodegenError> {
    not_supported("P3")
}

/// What `implicit_relations` found over the types and values one input generates: how many (from, to) pairs it related,
/// how many of them `types.subtype` holds for, and each pair breaking a law, written `from -> to`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImplicitLaws {
    pub pairs: u32,
    pub subtype_pairs: u32,
    pub subtype_without_converts: Vec<String>,
    pub widen_twice_differs: Vec<String>,
}

/// The native mirrors of R-401's `widen`, `types.converts` and `types.subtype` over the pairs of types and the values
/// `bytes` generate, at least one pair for every input: R-279's laws are that `types.subtype` holding implies
/// `types.converts` holds, and that `widen` applied twice equals `widen` applied once. Their differential against the
/// `std` bodies runs through the interpreter, P5.
pub fn implicit_relations(_bytes: &[u8]) -> ImplicitLaws {
    not_supported("P2")
}

/// What one resolver gives for a generated expression: one solution, the candidate chosen at each node in node
/// order, or an error, R-282.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Resolution {
    Solution { choice: Vec<u32> },
    Error,
}

/// One `overload` case: both resolvers' outcomes and what the generated case holds, so a run can show it generated
/// every shape the brute force must cover.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverloadVerdict {
    pub brute_force: Resolution,
    pub two_pass: Resolution,
    /// The expression's nodes, 1 to 8.
    pub nodes: u32,
    /// An operator joins two known operand types by widening, R-031.
    pub widening: bool,
    /// An untyped literal's class decides a node, R-261, R-282.
    pub literal_class: bool,
    /// A node fits only in the second tier, the conversions of R-279.
    pub conversion_tier: bool,
    /// A call node's fitting candidates differ only in their return type, R-186, from P6.
    pub return_type_only: bool,
    /// An expected-type hole, a `let` annotation, a parameter or a returned value, decides a node, R-282, from P6.
    pub expected_type_hole: bool,
    /// A node without an expected type keeps several candidates, the error of `let start := origin();`, from P6.
    pub hole_missing: bool,
}

/// A generated overload set and an expression over it of up to 8 nodes: the brute-force resolver, which enumerates
/// every assignment of candidates to the expression's nodes, widening, literal classes and the conversion tier
/// included, and the two-pass resolver of R-282 must agree on one solution and its choice, or on an error, R-346.
/// P2 lands it over parameter types; P6 widens it to return types, R-186: candidates differing in their return types,
/// some only in them, the brute force keeping each assignment whose result-type sets meet the expected type of each
/// hole, a hole carrying or lacking one. The brute force is `overloads::overload_resolve` over
/// `overloads::overload_generate`'s case, the one brute-force overload answer, COMPILER_SPEC, Fuzzing. Panics naming both
/// when they disagree; returns the case's verdict.
pub fn overload(bytes: &[u8]) -> OverloadVerdict {
    match overload_compare(bytes, |resolution| resolution) {
        Ok(verdict) => verdict,
        Err(disagreement) => panic!("{disagreement}"),
    }
}

/// `overload`'s comparison with the two-pass resolver's result passed through `two_pass_hook` first, so a test plants
/// a disagreement: the case's verdict, both resolvers agreeing, or the disagreement naming both results.
pub fn overload_compare(bytes: &[u8], two_pass_hook: fn(Resolution) -> Resolution) -> Result<OverloadVerdict, String> {
    let OverloadCase { set, source, .. } = overload_generate(seed_of(bytes));
    let judged = overload_judge(&set);
    let checked = overload_check(&set, &source);
    if let Some(difference) = names_differ(&set, &judged.resolution, &checked) {
        return Err(format!("{difference}, {:?}\n{source}", checked.messages));
    }
    let without_names = |resolution| match resolution {
        overloads::Resolution::Unique(choice) => Resolution::Solution { choice },
        overloads::Resolution::Error { .. } => Resolution::Error,
    };
    let brute_force = without_names(judged.resolution);
    let two_pass = two_pass_hook(without_names(checked.resolution));
    if brute_force != two_pass {
        let messages = checked.messages;
        return Err(format!(
            "the brute force gives {brute_force:?}, the two-pass resolver {two_pass:?}, {messages:?}\n{source}"
        ));
    }
    Ok(OverloadVerdict {
        brute_force,
        two_pass,
        nodes: u32::try_from(set.nodes.len()).expect("a case has at most eight nodes"),
        widening: judged.joined,
        literal_class: judged.literal,
        conversion_tier: judged.converted,
        return_type_only: false,
        expected_type_hole: false,
        hole_missing: false,
    })
}

/// The seed an input names: its bytes hashed, FNV-1a, so any bytes are an input and each is one case.
fn seed_of(bytes: &[u8]) -> Seed {
    let hash = bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
    Seed(hash)
}

/// Where the errors of the brute force and of the checker name other candidates, `None` where they agree. The checker
/// names the overloads of a name; the one declaration of a name is told by its parameter or not at all, so it counts
/// only where a name has several. An error of one value, as of a literal out of its type's range, names no candidate,
/// so those are asked for only where every error is about a choice.
fn names_differ(set: &OverloadSet, brute: &overloads::Resolution, checked: &OverloadChecked) -> Option<String> {
    let overloads::Resolution::Error { candidates: expected } = brute else { return None };
    let overloads::Resolution::Error { candidates: named } = &checked.resolution else { return None };
    let symbol = |one: &Candidate| one.name.rsplit('.').next().map(str::to_owned);
    let is_overloaded = |one: &&u32| {
        let own = symbol(&set.candidates[**one as usize]);
        set.candidates.iter().filter(|other| symbol(other) == own).count() > 1
    };
    let is_missing = expected.iter().filter(is_overloaded).any(|one| !named.contains(one));
    let is_unexpected = named.iter().filter(is_overloaded).any(|one| !expected.contains(one));
    (is_missing && checked.is_of_choices || is_unexpected)
        .then(|| format!("the brute force's error names {expected:?}, the two-pass resolver's {named:?}"))
}

thread_local! {
    /// The program a thread checks its cases in, one after another, as an editor's program is edited.
    static OVERLOAD_PROGRAM: RefCell<Database> = RefCell::new(overload_program());
}

/// A program of these files, those of the library under `CHECK_LIBRARY_PATH`.
fn program_of(paths: &[PathBuf], texts: Vec<SourceText>) -> Database {
    let mut database = Database::new(check_layout(), 1, SHADER_COMPILER);
    database.apply_edit(paths, texts);
    database
}

/// A program of the prelude without the operators and conversions of its scalars, so that a case's candidates are all
/// there are.
fn overload_program() -> Database {
    let (paths, texts) = std_reached(&[])
        .into_iter()
        .map(|(path, text)| {
            let is_prelude = path == library_path("core.nl");
            let text = if is_prelude { scalar_attachments_drop(text) } else { text.to_vec() };
            (Path::new(CHECK_LIBRARY_PATH).join(path), SourceText::read(text))
        })
        .unzip::<_, _, Vec<_>, Vec<_>>();
    program_of(&paths, texts)
}

/// The prelude's text without each declaration attached to a scalar, `u8.(_ + _)`.
fn scalar_attachments_drop(core: &[u8]) -> Vec<u8> {
    let core = std::str::from_utf8(core).expect("the prelude is UTF-8");
    let attaches = |declaration: &&str| {
        let owners = Scalar::ALL.iter().map(|scalar| format!("pub const {}.(_", scalar.name()));
        !owners.into_iter().any(|owner| declaration.contains(&owner))
    };
    core.split_inclusive(";\n").filter(attaches).collect::<String>().into_bytes()
}

/// Where the checker's answer to a set differs from the one expected: the candidate each call takes in evaluation
/// order, or the candidates its errors name.
pub fn overload_difference(set: &OverloadSet, expected: &overloads::Resolution) -> Option<String> {
    let checked = overload_check(set, &overloads::program_text(set).0);
    let are_errors = [expected, &checked.resolution].map(|one| matches!(one, overloads::Resolution::Error { .. }));
    if are_errors == [true; 2] {
        return names_differ(set, expected, &checked);
    }
    (checked.resolution != *expected)
        .then(|| format!("{:?}, not {expected:?}, {:?}", checked.resolution, checked.messages))
}

/// The checker's answer over a case, what its errors say, and whether each error is about the choice among overloads, so
/// that it names the candidates.
struct OverloadChecked {
    resolution: overloads::Resolution,
    messages: Vec<String>,
    is_of_choices: bool,
}

fn overload_check(set: &OverloadSet, source: &str) -> OverloadChecked {
    OVERLOAD_PROGRAM.with_borrow_mut(|database| {
        let path = PathBuf::from(CHECK_PATH);
        database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(source.as_bytes().to_vec())]);
        let file = database.file(&path).expect("the edit holds the program");
        let mut functions: Vec<PlacedDeclaration> = database.declarations_placed(file).to_vec();
        functions.retain(|one| one.kind == DeclarationKind::Function);
        let (main, candidates) = functions.split_last().expect("a case's program ends in `main`");
        assert_eq!(candidates.len(), set.candidates.len(), "each candidate is a function\n{source}");
        let diagnostics = database.declaration_diagnostics(main.declaration);
        if !diagnostics.is_empty() {
            let named = candidates_named(&diagnostics, candidates, main);
            // A call of one function says what is wrong with it, and names no candidate.
            let is_of_choice = |diagnostic: &Diagnostic| {
                let is_no_overload =
                    diagnostic.code == Code::ArgumentsInvalid && diagnostic.message.starts_with("no overload");
                // No function of the root gives the type its place wants.
                let is_unwanted = diagnostic.code == Code::TypeMismatch
                    && diagnostic.labels.iter().any(|label| label.text == "not of the type");
                let is_choice =
                    matches!(diagnostic.code, Code::OverloadAmbiguous | Code::OperatorUnknown | Code::TypeUnstated);
                is_choice || is_no_overload || is_unwanted
            };
            return OverloadChecked {
                resolution: overloads::Resolution::Error { candidates: named },
                is_of_choices: diagnostics.iter().all(is_of_choice),
                messages: diagnostics.into_iter().map(|diagnostic| diagnostic.message).collect(),
            };
        }
        let body = database.body_check(main.declaration);
        let mut callees = Vec::new();
        callees_collect(&body, statement_value(&body), &mut callees);
        let candidate = |callee: &u32| {
            let called = body.callees[*callee as usize].declaration(database);
            let index = candidates.iter().position(|one| one.declaration == called);
            u32::try_from(index.expect("the program calls its own functions alone")).expect("a case has few candidates")
        };
        let taken = callees.iter().map(candidate).collect();
        OverloadChecked { resolution: overloads::Resolution::Unique(taken), messages: Vec::new(), is_of_choices: false }
    })
}

/// The candidates the diagnostics point into, ascending: each stands before `main`, where an error itself stands.
fn candidates_named(
    diagnostics: &[Diagnostic],
    candidates: &[PlacedDeclaration],
    main: &PlacedDeclaration,
) -> Vec<u32> {
    let labels = diagnostics.iter().flat_map(|diagnostic| &diagnostic.labels);
    let starts = labels.map(|label| label.span.start).filter(|&start| start < main.start);
    let named = starts
        .map(|start| u32::try_from(candidates.partition_point(|one| one.start <= start)).expect("few candidates") - 1);
    let named: BTreeSet<u32> = named.collect();
    named.into_iter().collect()
}

/// The value of the body's last statement, `let chosen := value;`.
fn statement_value(body: &CheckedBody) -> u32 {
    let own = body.blocks.last().expect("a body has a block");
    let last = body.statements[own.statements[1] as usize - 1];
    let Statement::Let { value, .. } = last else { panic!("a case ends in its `let`, not in {last:?}") };
    value
}

/// The callees an expression calls, arguments left to right before the call they feed, R-326.
fn callees_collect(body: &CheckedBody, expression: u32, callees: &mut Vec<u32>) {
    let written = body.expressions[expression as usize];
    if let Expression::Call { callee, arguments } = written {
        for &argument in body.list(arguments) {
            callees_collect(body, argument, callees);
        }
        callees.push(callee);
    } else if let Expression::Read(place) | Expression::Address(place) = written
        && let Place::Pointee(held) | Place::Value(held) = body.places[place as usize]
    {
        callees_collect(body, held, callees);
    }
}

/// A template expanded at a generated caller and at the same caller with its names renamed resolve alike, each name
/// to the binding a reference scope-set resolver gives it: alpha-equivalent under renames in the caller, R-271.
pub fn hygiene(_bytes: &[u8]) {
    not_supported("P1b")
}

/// A bug planted in the side a differential target checks, so a standing test shows the target finds it: a
/// differential is trusted only once it finds planted bugs, PROJECT_SPEC, Plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plant {
    /// The fold reads every group's associativity reversed, `.left` as `.right` and `.right` as `.left`, R-269.
    FoldAssociativityFlipped,
    /// The fold drops one `higher_than` edge of the group graph, so two related groups read as unrelated, R-269.
    FoldGroupEdgeDropped,
    /// The resolver resolves a name a template binds to a caller's binding of the same name, R-271.
    HygieneCallerCaptures,
    /// The expansion of `and` runs its right operand when its left is `false`, R-101, R-275.
    ExpansionAndEager,
}

/// Chains over a random group graph fold as precedence climbing over that graph does, R-269.
pub fn fold(bytes: &[u8]) {
    if let Err(difference) = fold_compare(bytes, None) {
        panic!("{difference}");
    }
}

const FOLD_GROUPS_MAX: u64 = 6;
const FOLD_CHAINS_MAX: u64 = 4;
const FOLD_OPERANDS_MAX: u64 = 8;
/// One infix symbol per group, and one that is both its prefix and its postfix.
const FOLD_INFIXES: [&str; FOLD_GROUPS_MAX as usize] = ["<+>", "<*>", "<%>", "<&>", "<|>", "<^>"];
const FOLD_UNARIES: [&str; FOLD_GROUPS_MAX as usize] = ["++", "**", "%%", "&&", "||", "^^"];
/// Each infix run into the ungrouped prefix, one symbol nothing declares, R-257.
const FOLD_RUNS: [&str; FOLD_GROUPS_MAX as usize] = ["<+>~", "<*>~", "<%>~", "<&>~", "<|>~", "<^>~"];
const FOLD_OPERANDS: [&str; FOLD_OPERANDS_MAX as usize] = ["a", "b", "c", "d", "e", "f", "g", "h"];
/// Declared by the prelude without a group.
const FOLD_UNGROUPED_PREFIX: &str = "~";
const FOLD_UNGROUPED_POSTFIX: &str = "!";
/// Declared nowhere, so hidden while an import is missing.
const FOLD_UNDECLARED_PREFIX: &str = "~~";
const FOLD_UNDECLARED_POSTFIX: &str = "!!";
/// Infix symbols of a literal that did not read whole: marked with a name it may hide, and with its unread entry.
const FOLD_HIDDEN_INFIX: &str = "<!>";
const FOLD_UNREAD_INFIX: &str = "<?>";
/// An infix symbol whose one declaration names no group.
const FOLD_UNMARKED_INFIX: &str = "<~>";

/// The files of a `fold` case, each seeing the groups of those before it, and `ops.nl` those of `main.nl` in a cycle.
const FOLD_FILES: u64 = 3;
const FOLD_CORE: usize = 0;
const FOLD_LIBRARY: usize = 1;
const FOLD_MAIN: usize = 2;
const FOLD_CHAIN_PREFIX: &str = "const value := fn() -> b8 { return ";

/// The choices an input makes, one byte each, 0 past its end.
struct Choices<'bytes>(std::slice::Iter<'bytes, u8>);

impl Choices<'_> {
    fn below(&mut self, bound: u64) -> usize {
        (u64::from(self.0.next().copied().unwrap_or(0)) % bound) as usize
    }
}

/// Where a case's groups and operators stand and what of its program is missing.
struct FoldProgram {
    /// Per group, the file whose literal declares it.
    owners: Vec<usize>,
    /// Per group, the file that declares its operators.
    heads: Vec<usize>,
    not_group: usize,
    /// `main.nl` imports a file the program does not hold.
    import_missing: bool,
    /// The file whose literal has an entry that is none, and one whose value is none.
    literal_bad: Option<usize>,
    /// The file whose import of `std/meta` is misspelt, so that all its groups are hidden.
    meta_missing: Option<usize>,
    /// `ops.nl` imports `main.nl` too.
    cycle: bool,
    /// The group whose entry names one that no scope declares, and whether in `higher_than`.
    misspelt: Option<(usize, bool)>,
    /// A relation left out of the graph because a group would bridge two others with it.
    refused: Option<[usize; 2]>,
    /// The file that gives the prelude's ungrouped prefix a group.
    ungrouped_marked: Option<usize>,
    /// `main.nl` declares the first group's infix once more, without a mark.
    overload_unmarked: bool,
}

impl FoldProgram {
    /// The group whose entry states a relation: of two files' the later one's, in a cycle and between two groups of
    /// one file the first where it is odd, so both fields are read and an imported group places itself.
    fn stater(&self, [from, to]: [usize; 2]) -> usize {
        let [first, second] = [self.owners[from], self.owners[to]];
        let either = first == second || self.cycle && first.min(second) != FOLD_CORE;
        if if either { from % 2 == 1 } else { first > second } { from } else { to }
    }

    fn relations(&self, graph: &GroupGraph) -> Vec<([usize; 2], usize)> {
        graph.tighter.iter().map(|&edge| (edge, self.owners[self.stater(edge)])).collect()
    }

    /// Whether a file's groups relate two it imports that nothing else joins, which R-269 refuses.
    fn bridges(&self, graph: &GroupGraph) -> bool {
        let relations = self.relations(graph);
        let count = self.owners.len();
        (0..count)
            .any(|from| (0..count).any(|to| graph.above(from, to) && !fold_joined(&self.owners, &relations, from, to)))
    }

    /// Whether an import no file answers hides what else the program may declare. One of `core.nl` does not: it is read
    /// by its outline, and its import in error is reported where the program reads it.
    fn incomplete(&self) -> bool {
        self.import_missing || self.meta_missing.is_some_and(|file| file != FOLD_CORE)
    }

    /// What the program says of a group's operators.
    fn declared(&self, group: usize) -> OperatorGroup {
        if self.meta_missing == Some(self.owners[group]) {
            OperatorGroup::Hidden
        } else {
            OperatorGroup::Declared(group)
        }
    }

    /// The graph without the relations of hidden groups, and what the other groups' entries lost with them.
    fn visible(&self, graph: &GroupGraph) -> GroupGraph {
        let hidden = |group: usize| self.declared(group) == OperatorGroup::Hidden;
        let mut visible = graph.clone();
        visible.tighter.retain(|&[from, to]| !hidden(from) && !hidden(to));
        // The entries that lost a group they stand above, and one they stand below.
        let mut lost: Vec<(usize, bool)> = self.misspelt.into_iter().filter(|&(group, _)| !hidden(group)).collect();
        for &[from, to] in graph.tighter.iter().filter(|&&edge| !hidden(self.stater(edge))) {
            if hidden(to) {
                lost.push((from, true));
            }
            if hidden(from) {
                lost.push((to, false));
            }
        }
        let mut owners = self.owners.clone();
        if let Some(file) = self.literal_bad {
            // The entry that did not read is a group after the graph's own.
            owners.push(file);
            // A nameless entry may be one that places each other group of its literal.
            lost.extend(
                (0..owners.len()).filter(|&group| owners[group] == file).flat_map(|own| [(own, true), (own, false)]),
            );
        }
        let count = owners.len();
        let mut relations = self.relations(&visible);
        for (own, below) in lost {
            let file = owners[own];
            let named = (0..count).filter(|&other| other != own && (file != FOLD_CORE || owners[other] == FOLD_CORE));
            relations.extend(named.map(|other| (if below { [own, other] } else { [other, own] }, file)));
        }
        let pairs = (0..count).flat_map(|from| (0..count).map(move |to| [from, to]));
        visible.lost = pairs.filter(|&[from, to]| from != to && fold_joined(&owners, &relations, from, to)).collect();
        visible
    }

    /// The group as `file` names it, `None` for one of a later file.
    fn name(&self, group: usize, file: usize) -> Option<String> {
        match self.owners[group] {
            FOLD_MAIN if file == FOLD_LIBRARY && self.cycle => Some(format!("main.g{group}")),
            owner if owner > file => None,
            FOLD_LIBRARY if file == FOLD_MAIN => Some(format!("ops.g{group}")),
            _ => Some(format!(".g{group}")),
        }
    }
}

/// Whether `relations`, each with the file that states it, join `from` to `to` below it by a path no file bridges,
/// `owners` the file of each group:
/// the relations between two files are the steps, and one follows another unless the file between them states both.
fn fold_joined(owners: &[usize], relations: &[([usize; 2], usize)], from: usize, to: usize) -> bool {
    let owner = |group: usize| owners[group];
    let (within, across): (Vec<_>, Vec<_>) = relations.iter().partition(|([from, to], _)| owner(*from) == owner(*to));
    let mut closed = vec![vec![false; owners.len()]; owners.len()];
    for (above, row) in closed.iter_mut().enumerate() {
        let mut open = vec![above];
        while let Some(group) = open.pop() {
            if !std::mem::replace(&mut row[group], true) {
                open.extend(within.iter().filter(|(edge, _)| edge[0] == group).map(|(edge, _)| edge[1]));
            }
        }
    }
    let mut taken = vec![false; across.len()];
    let mut steps: Vec<usize> = (0..across.len()).filter(|&step| closed[from][across[step].0[0]]).collect();
    while let Some(step) = steps.pop() {
        if std::mem::replace(&mut taken[step], true) {
            continue;
        }
        let ([_, entry], stated) = across[step];
        if closed[entry][to] {
            return true;
        }
        let follows = |&next: &usize| {
            let ([exit, _], next_stated) = across[next];
            closed[entry][exit] && !(stated == owner(entry) && next_stated == owner(entry))
        };
        steps.extend((0..across.len()).filter(follows));
    }
    closed[from][to]
}

/// A graph whose relations all lead from an earlier group to a later one, so none closes a cycle, over the files of
/// `program`, none of whose groups bridges two it imports.
fn fold_graph(choices: &mut Choices<'_>) -> (GroupGraph, FoldProgram) {
    let count = 1 + choices.below(FOLD_GROUPS_MAX);
    let associativities =
        (0..count).map(|_| [Associates::Left, Associates::Right, Associates::None][choices.below(3)]).collect();
    let pairs = (0..count).flat_map(|from| (from + 1..count).map(move |to| [from, to]));
    let relations: Vec<[usize; 2]> = pairs.filter(|_| choices.below(2) == 0).collect();
    let owners: Vec<usize> = (0..count).map(|_| choices.below(FOLD_FILES)).collect();
    let mut program = FoldProgram {
        heads: owners.iter().map(|&owner| if choices.below(2) == 0 { owner } else { FOLD_MAIN }).collect(),
        owners,
        not_group: choices.below(count as u64),
        import_missing: choices.below(4) == 1,
        literal_bad: (choices.below(4) == 1).then(|| choices.below(FOLD_FILES)),
        overload_unmarked: choices.below(2) == 1,
        meta_missing: (choices.below(8) == 1).then(|| choices.below(FOLD_FILES)),
        cycle: choices.below(2) == 1,
        misspelt: (choices.below(8) == 1).then(|| (choices.below(count as u64), choices.below(2) == 1)),
        refused: None,
        ungrouped_marked: (choices.below(8) == 1).then(|| FOLD_LIBRARY + choices.below(2)),
    };
    // A file whose literal is not read has no bad entry in it.
    program.literal_bad = program.literal_bad.filter(|&file| program.meta_missing != Some(file));
    let mut graph = GroupGraph { associativities, tighter: Vec::new(), lost: Vec::new() };
    for relation in relations {
        graph.tighter.push(relation);
        if program.bridges(&graph) {
            program.refused = graph.tighter.pop();
        }
    }
    (graph, program)
}

/// A chain over the graph's operators and its text, each token at its start.
fn fold_chain(choices: &mut Choices<'_>, program: &FoldProgram) -> (Vec<ChainToken>, String) {
    use OperatorGroup::{Hidden, Undeclared, Ungrouped, Unread};
    let groups = program.owners.len() as u64;
    let missing = |otherwise: OperatorGroup| if program.incomplete() { Hidden } else { otherwise };
    let mut tokens: Vec<ChainToken> = Vec::new();
    let mut text = String::new();
    let operands = 2 + choices.below(FOLD_OPERANDS_MAX - 1);
    for (index, operand) in FOLD_OPERANDS.iter().enumerate().take(operands) {
        // The run before this operand holds its prefix.
        let run_before = tokens.last().is_some_and(|token| FOLD_RUNS.contains(&token.text));
        let mut push = |written: &'static str, role: ChainRole, group: OperatorGroup| {
            tokens.push(ChainToken { text: written, start: text.len() as u32, role, group });
            text.push_str(written);
            if written == "not" {
                text.push(' ');
            }
        };
        if choices.below(8) == 1 && !run_before {
            push("not", ChainRole::Prefix, program.declared(program.not_group));
        }
        match choices.below(8) {
            _ if run_before => {}
            1 => {
                let group = choices.below(groups);
                push(FOLD_UNARIES[group], ChainRole::Prefix, program.declared(group));
            }
            2 => push(FOLD_UNGROUPED_PREFIX, ChainRole::Prefix, Ungrouped),
            3 => push(FOLD_UNDECLARED_PREFIX, ChainRole::Prefix, missing(Ungrouped)),
            _ => {}
        }
        push(operand, ChainRole::Operand, Ungrouped);
        match choices.below(8) {
            1 => {
                let group = choices.below(groups);
                push(FOLD_UNARIES[group], ChainRole::Postfix, program.declared(group));
            }
            2 => push(FOLD_UNGROUPED_POSTFIX, ChainRole::Postfix, Ungrouped),
            3 => push(FOLD_UNDECLARED_POSTFIX, ChainRole::Postfix, missing(Ungrouped)),
            _ => {}
        }
        if index + 1 == operands {
            break;
        }
        let ends_bare = tokens.last().is_some_and(|token| token.role == ChainRole::Operand);
        let group = choices.below(groups);
        let (infix, meaning) = match choices.below(16) {
            1 if ends_bare => (FOLD_RUNS[group], missing(Undeclared)),
            2 if program.import_missing => (FOLD_UNMARKED_INFIX, Hidden),
            3 if program.literal_bad.is_some() => (FOLD_HIDDEN_INFIX, Hidden),
            4 if program.literal_bad.is_some() => (FOLD_UNREAD_INFIX, Unread),
            _ => (FOLD_INFIXES[group], program.declared(group)),
        };
        let space = if FOLD_RUNS.contains(&infix) { "" } else { " " };
        text.push_str(space);
        tokens.push(ChainToken { text: infix, start: text.len() as u32, role: ChainRole::Infix, group: meaning });
        text.push_str(infix);
        text.push_str(space);
    }
    (tokens, text)
}

/// The three files' heads and literals, `core.nl`, `ops.nl` and `main.nl`, without `main.nl`'s chains; `planted` is
/// the graph their literals state.
fn fold_files(planted: &GroupGraph, program: &FoldProgram) -> [String; FOLD_FILES as usize] {
    let mut files =
        ["core", "ops", "main"].map(|scope| format!("scope {scope};\n\nconst meta := scope \"std/meta\";\n"));
    if let Some(file) = program.meta_missing {
        files[file] = files[file].replace("std/meta", "std/metta");
    }
    files[FOLD_MAIN].push_str("const ops := scope \"ops\";\n");
    if program.cycle {
        files[FOLD_LIBRARY].push_str("const main := scope \"main\";\n");
    }
    if let Some(file) = program.ungrouped_marked {
        let head = format!("@precedence(.g0) pub const ({FOLD_UNGROUPED_PREFIX} _): fn(value: b8) -> b8;\n");
        files[file].push_str(&head);
    }
    if program.import_missing {
        files[FOLD_MAIN].push_str("const gone := scope \"gone\";\n");
        files[FOLD_MAIN].push_str(&format!("const (_ {FOLD_UNMARKED_INFIX} _): fn(value: b8) -> b8;\n"));
    }
    if program.overload_unmarked {
        files[FOLD_MAIN].push_str(&format!("const (_ {} _): fn(value: b8) -> b8;\n", FOLD_INFIXES[0]));
    }
    for name in [format!("({FOLD_UNGROUPED_PREFIX} _)"), format!("(_ {FOLD_UNGROUPED_POSTFIX})")] {
        files[FOLD_CORE].push_str(&format!("pub const {name}: fn(value: b8) -> b8;\n"));
    }
    for (file, text) in files.iter_mut().enumerate() {
        let mut head = |group: &str, name: String| {
            text.push_str(&format!("@precedence({group}) pub const {name}: fn(value: b8) -> b8;\n"));
        };
        for group in (0..program.owners.len()).filter(|&group| program.heads[group] == file) {
            let Some(named) = program.name(group, file) else { continue };
            let (infix, unary) = (FOLD_INFIXES[group], FOLD_UNARIES[group]);
            for name in [format!("(_ {infix} _)"), format!("({unary} _)"), format!("(_ {unary})")] {
                head(&named, name);
            }
            if group == program.not_group {
                head(&named, "(not _)".to_owned());
            }
        }
        if program.literal_bad == Some(file) {
            head(".hidden", format!("(_ {FOLD_HIDDEN_INFIX} _)"));
            head(".unread", format!("(_ {FOLD_UNREAD_INFIX} _)"));
        }
        text.push_str("pub const PRECEDENCE := meta.precedence_groups(.{\n");
        if program.literal_bad == Some(file) {
            text.push_str("    7,\n    .unread = 7,\n");
        }
        for group in (0..program.owners.len()).filter(|&group| program.owners[group] == file) {
            let named = |higher: bool| -> String {
                let states = |&&edge: &&[usize; 2]| program.stater(edge) == group && (edge[0] == group) == higher;
                let misspelt = if program.misspelt == Some((group, higher)) { ".nope, " } else { "" };
                let others = planted.tighter.iter().filter(states).map(|&[from, to]| if higher { to } else { from });
                others.filter_map(|other| program.name(other, file)).map(|name| format!("{name}, ")).collect::<String>()
                    + misspelt
            };
            let associativity = match planted.associativities[group] {
                Associates::Left => "left",
                Associates::Right => "right",
                Associates::None => "none",
            };
            text.push_str(&format!(
                "    .g{group} = .{{ higher_than = .{{ {}}}, lower_than = .{{ {}}}, \
                 associativity = .{associativity} }},\n",
                named(true),
                named(false)
            ));
        }
        text.push_str("});\n");
    }
    files
}

/// The graph a plant makes the literals state in place of `graph`.
fn fold_planted(graph: &GroupGraph, program: &FoldProgram, plant: Option<Plant>) -> GroupGraph {
    let mut planted = graph.clone();
    match plant {
        Some(Plant::FoldAssociativityFlipped) => {
            for associates in &mut planted.associativities {
                *associates = match associates {
                    Associates::Left => Associates::Right,
                    Associates::Right => Associates::Left,
                    Associates::None => Associates::None,
                };
            }
        }
        Some(Plant::FoldGroupEdgeDropped) => {
            // The last relation without which no group bridges two others.
            for index in (0..graph.tighter.len()).rev() {
                planted.tighter.remove(index);
                if !program.bridges(&planted) {
                    break;
                }
                planted.tighter.clone_from(&graph.tighter);
            }
        }
        // The other plants are of the other targets.
        Some(Plant::HygieneCallerCaptures | Plant::ExpansionAndEager) | None => {}
    }
    planted
}

/// Folds the first chain of the declaration: its tree's text, or its one diagnostic, `None` where another hides it.
fn fold_first(database: &Database, declaration: Declaration) -> Result<Result<String, Option<Diagnostic>>, String> {
    let syntax = database.declaration_syntax(declaration).expect("the declaration is main.nl's");
    let folded = database.expression_fold(declaration);
    match (folded.chains.first().and_then(|chain| chain.root), folded.diagnostics.as_slice()) {
        (Some(root), []) => Ok(Ok(folded.text(&syntax, root))),
        (None, []) => Ok(Err(None)),
        (None, [diagnostic]) => Ok(Err(Some(diagnostic.clone()))),
        (root, diagnostics) => Err(format!("the fold gives {root:?} and {diagnostics:?}")),
    }
}

/// The fold target's comparison over the chains, group graph and program `bytes` generates, with `plant` put into the
/// fold: the number of chains folded and checked against precedence climbing over the same graph, or the first chain
/// whose trees differ, R-269. The groups and operators stand in a prelude, a library and the chains' own file, an
/// import or a part of a literal missing in some. The fold reads the graph from their sources, so a plant is literals
/// stating another graph than the reference climbs. A chain whose diagnostic has a certain fix folds clean with it.
pub fn fold_compare(bytes: &[u8], plant: Option<Plant>) -> Result<u64, String> {
    let mut choices = Choices(bytes.iter());
    let (graph, program) = fold_graph(&mut choices);
    let chains: Vec<(Vec<ChainToken>, String)> =
        (0..1 + choices.below(FOLD_CHAINS_MAX)).map(|_| fold_chain(&mut choices, &program)).collect();
    let [core, library, main] = fold_files(&fold_planted(&graph, &program, plant), &program);
    let main_text = |chains: &mut dyn Iterator<Item = String>| -> SourceText {
        let chains: String = chains.map(|chain| chain + "\n").collect();
        SourceText::read(format!("{main}{chains}").into_bytes())
    };
    let main_path = PathBuf::from(CHECK_PATH);
    let source = main_text(&mut chains.iter().map(|(_, text)| format!("{FOLD_CHAIN_PREFIX}{text}; }};")));
    let mut database = fold_database(&core, &library, source);
    for &file in database.files() {
        let diagnostics = database.file_diagnostics(file);
        assert!(diagnostics.is_empty(), "{} parses: {diagnostics:?}", database.path(file).display());
    }
    let problems = database.precedence_table().problems().to_vec();
    // The name no scope declares is one the file's bad entry may have declared, or the prelude's hidden literal.
    let misspelt = program.misspelt.is_some_and(|(group, _)| {
        let hides = |file: usize| program.literal_bad == Some(file) || program.meta_missing == Some(file);
        !hides(program.owners[group]) && !hides(FOLD_CORE)
    });
    let expected = usize::from(misspelt)
        + 2 * usize::from(program.literal_bad.is_some())
        + usize::from(program.ungrouped_marked.is_some());
    if problems.len() != expected {
        return Err(format!("the program's groups give {problems:?}, {expected} expected"));
    }
    let values = |database: &Database| {
        let main = database.file(&main_path).expect("main.nl is held");
        let summary = database.file_summary(main);
        let named = summary.entries.iter().zip(&summary.declarations);
        named.filter(|(entry, _)| summary.text_of(entry.name) == "value").map(|(_, &value)| value).collect::<Vec<_>>()
    };
    let visible = program.visible(&graph);
    let mut fixed: Vec<String> = Vec::new();
    for ((tokens, text), &declaration) in chains.iter().zip(&values(&database)) {
        let found = match fold_first(&database, declaration).map_err(|error| format!("`{text}`: {error}"))? {
            Ok(tree) => Ok(tree),
            Err(None) => Err(ChainError::Hidden),
            Err(Some(diagnostic)) => {
                let certain = |edit: &Edit| edit.applicability == Applicability::Certain;
                if !diagnostic.edits.is_empty() && diagnostic.edits.iter().all(certain) {
                    let mut edits = diagnostic.edits.clone();
                    edits.sort_by_key(|edit| std::cmp::Reverse(edit.span.start));
                    let mut declaration = format!("{FOLD_CHAIN_PREFIX}{text}; }};");
                    for edit in edits {
                        declaration.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
                    }
                    fixed.push(declaration);
                }
                let start = diagnostic.primary().map_or(0, |label| label.span.start) - FOLD_CHAIN_PREFIX.len() as u32;
                Err(match diagnostic.code {
                    Code::ChainInvalid => ChainError::NoChain(start),
                    Code::ParenthesesNeeded => ChainError::Parentheses(start),
                    Code::OperatorUnknown => ChainError::Undeclared(start),
                    code => return Err(format!("`{text}` gives {code}: {diagnostic:?}")),
                })
            }
        };
        let climbed = precedence_climb(&visible, tokens);
        if found != climbed {
            return Err(format!("`{text}` over {visible:?} folds to {found:?}, precedence climbing gives {climbed:?}"));
        }
    }
    if !fixed.is_empty() {
        database.apply_edit(std::slice::from_ref(&main_path), vec![main_text(&mut fixed.iter().cloned())]);
        for (text, &declaration) in fixed.iter().zip(&values(&database)) {
            for chain in &database.expression_fold(declaration).chains {
                if chain.root.is_none() {
                    return Err(format!("the certain fix `{text}` does not fold"));
                }
            }
        }
    }
    fold_bridge_refused(graph, &program)?;
    Ok(chains.len() as u64)
}

fn fold_database(core: &str, library: &str, main: SourceText) -> Database {
    let [core_path, meta_path] =
        ["core.nl", "meta.nl"].map(|name| Path::new(CHECK_LIBRARY_PATH).join(library_path(name)));
    let paths = [core_path, meta_path, "/project/ops.nl".into(), CHECK_PATH.into()];
    let [core, meta, library] = [core, "scope meta;\n", library].map(|text| SourceText::read(text.as_bytes().to_vec()));
    program_of(&paths, vec![core, meta, library, main])
}

/// Puts the relation back that was left out for the bridge it made: where nothing of the program is missing, the table
/// must end the run at it, as `TODO.md`'s question on bridging groups leaves it.
fn fold_bridge_refused(mut graph: GroupGraph, program: &FoldProgram) -> Result<(), String> {
    graph.tighter.extend(program.refused);
    let hides_nothing = !program.incomplete() && program.meta_missing.is_none();
    let whole = hides_nothing && program.literal_bad.is_none() && program.misspelt.is_none();
    if !whole || !program.bridges(&graph) {
        return Ok(());
    }
    static QUIET: std::sync::Once = std::sync::Once::new();
    QUIET.call_once(not_supported_unwinds);
    let [core, library, main] = fold_files(&graph, program);
    let database = fold_database(&core, &library, SourceText::read(main.into_bytes()));
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| database.precedence_table()));
    match ran.map_err(|payload| payload.downcast::<NotSupported>()) {
        Err(Ok(_)) => Ok(()),
        Err(Err(payload)) => std::panic::resume_unwind(payload),
        Ok(_) => Err(format!("{graph:?} over the files {:?} bridges two imported groups unseen", program.owners)),
    }
}

/// The hygiene target's comparison over the templates and callers `bytes` generates, with `plant` put into the
/// resolver: the number of names resolved and checked, each against the reference scope-set resolver and under a
/// renaming of the caller's bindings, or the first name that resolves otherwise, R-271.
pub fn hygiene_compare(_bytes: &[u8], _plant: Option<Plant>) -> Result<u64, String> {
    not_supported("P1b")
}

/// The template expansion differential over the program `bytes` generates, written with `if`, `else if`, `while`
/// with and without `limit`, `for` over a range, `and` and `or`, with `plant` put into the expansion: the program
/// built and run beside its twin in the core `switch` and `loop` those templates expand to, both held to one exit
/// code, standard output and trap, R-268, R-271, R-275. Gives the number of template uses the program holds, or how
/// the two runs differ.
pub fn expansion_compare(_bytes: &[u8], _plant: Option<Plant>) -> Result<u64, String> {
    not_supported("P1b")
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static HOOK_CALLS: Cell<u32> = const { Cell::new(0) };
    }

    /// The hook set here stands for libFuzzer's, which aborts the process in it.
    #[test]
    fn supported_run_keeps_only_a_later_phases_panic_from_the_hook() {
        std::panic::set_hook(Box::new(|_| HOOK_CALLS.set(HOOK_CALLS.get() + 1)));
        check(b"scope main;\nconst package := scope \"github.com/lsck0/sdl\";\n");
        supported_run(|| not_supported("P1a"));
        assert_eq!(HOOK_CALLS.get(), 0, "a later phase is no finding");
        assert!(std::panic::catch_unwind(|| supported_run(|| panic!("a finding"))).is_err());
        assert_eq!(HOOK_CALLS.get(), 1, "a finding reaches the hook");
        assert!(std::panic::catch_unwind(|| not_supported("P1a")).is_err());
        assert_eq!(HOOK_CALLS.get(), 2, "outside a target the hook sees every panic");
    }

    /// A module past `MODULE_FUNCTIONS_MAX` gives an object per part, and one the verifier rejects ends in its error,
    /// never in the count its one error leaves short.
    #[cfg(feature = "backend")]
    #[test]
    fn modules_verify_counts_a_split_modules_parts_and_names_a_rejection() {
        let split = || module_random(&mut Random::from_seed(Seed(1)), "split", MODULE_FUNCTIONS_MAX as u64 + 1);
        let whole = module_random(&mut Random::from_seed(Seed(2)), "whole", 1);
        let host = target_options(Target::host().expect("the host is a row of the target table"));
        modules_verify(vec![Arc::new(split()), Arc::new(whole)], &host, "a split and a whole module");
        let mut rejected = split();
        rejected.functions[0].instructions.pop();
        let payload = std::panic::catch_unwind(|| modules_verify(vec![Arc::new(rejected)], &host, "a broken module"))
            .expect_err("the verifier rejects a function without its terminator");
        let message = harness::sim::panic_message(payload.as_ref()).unwrap_or_default();
        let expected = format!("code generation for {} failed on a broken module: ", host.target.triple);
        assert!(message.starts_with(&expected), "{message}");
    }
}
