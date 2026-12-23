//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};

#[cfg(feature = "backend")]
use backend::bind::{INTERFACE_EXTENSION, header_bind};
#[cfg(feature = "backend")]
use backend::codegen_llvm::{CodegenError, CodegenOptions, MODULE_FUNCTIONS_MAX, TARGETS, Target, modules_generate};
#[cfg(feature = "backend")]
use backend::codegen_spirv::{Form, shader_generate};
#[cfg(feature = "backend")]
use backend::ir::{Module, VerifyError};
use frontend::check::{FunctionInput, Implementation, SignatureKind};
use frontend::database::{Database, Declaration, DeclarationSyntax, SourceFile, SourceText, panic_is_echo};
use frontend::diagnostic::{
    Applicability, Code, Diagnostic, Edit, FileId, LineIndex, NoteKind, Severity, SourceView, Span, diagnostic_json,
    render_human, render_json, render_short, render_terminal,
};
use frontend::exact::Number;
use frontend::interpret::{Object, Pointer, Value};
use frontend::lang::{self, Integer, LiteralError, Scalar};
use frontend::loader::{self, Layout};
use frontend::query;
use frontend::syntax::{self, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};
use harness::crash::{NotSupported, not_supported};
use harness::jobs::SimulatedExecutor;
#[cfg(feature = "backend")]
use harness::jobs::ThreadExecutor;
use harness::sim::{Faults, Platform, Random, Seed};

use crate::checkout::std_reached;
use crate::oracle::{Associates, ChainError, ChainRole, ChainToken, GroupGraph, OperatorGroup, precedence_climb};

use crate::evaluate::{self, Stop, USER_FORMS};
#[cfg(feature = "backend")]
use crate::executors::LoweringBug;
use crate::generate_body::program_check;
#[cfg(feature = "backend")]
use crate::generate_header::header_random;
#[cfg(feature = "backend")]
use crate::generate_ir::{module_random, module_random_blocks};
#[cfg(feature = "backend")]
use crate::generate_shader::{DEPTH_MAX, naga_accepts, shader_random};
use crate::session::{SESSION_STD_PATH, Script, edits_apply};

/// The most functions one `codegen` input's module holds.
#[cfg(feature = "backend")]
const CODEGEN_FUNCTIONS_MAX: u8 = 8;

/// No panic; the tokens' texts give the input, and `Eof` is the last token and the only one.
pub fn lex(bytes: &[u8]) {
    let tokens = frontend::syntax::lex(bytes);
    let texts: Vec<u8> = tokens.items(bytes).flat_map(|item| item.text.iter().copied()).collect();
    assert_eq!(texts, bytes, "the tokens' texts concatenate to the input");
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
    let layout = Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1);
    let edit = database.apply_edit(&[PathBuf::from(INCREMENTAL_PATH)], vec![SourceText::read(text.to_vec())]);
    (database, edit.added[0])
}

/// An edit answers as a fresh database does, R-381: the first byte splits the rest into a file's text before and
/// after the edit, and the edited database's summary, diagnostics and declaration copies equal those of a database
/// built from the new text alone, its `Edit::changed` naming exactly the keys whose copies differ.
pub fn incremental_edit(bytes: &[u8]) {
    let Some((&split, rest)) = bytes.split_first() else { return };
    let (before, after) = rest.split_at(usize::from(split) * rest.len() / usize::from(u8::MAX));
    let (mut edited, file) = database_fresh(before);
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

/// A value graph the input describes and a copy with its allocations relabelled encode equally, R-289, and the graph
/// with one written byte changed does not. The input gives the number of objects, then for each its pointers' targets
/// and its bytes, a missing byte zero; the relabelling turns the objects after the first by an amount it gives too.
pub fn canonical_encoding(bytes: &[u8]) {
    let mut input = bytes.iter().copied();
    let mut next = || input.next().unwrap_or(0);
    let count = usize::from(next()) % GRAPH_OBJECTS_MAX + 1;
    let turn = usize::from(next());
    let mut objects: Vec<Object> = Vec::with_capacity(count);
    for _ in 0..count {
        let pointers = usize::from(next()) % (GRAPH_POINTERS_MAX + 1);
        let plain = usize::from(next()) % 16 + 1;
        // Each pointer's eight bytes, then the plain ones, some of them left unwritten.
        let mut object = Object::unwritten(pointers * 8 + plain);
        object.mark(0, pointers * 8, true);
        for index in 0..pointers {
            let (target, inside) = (usize::from(next()) % count, u64::from(next()));
            object.pointers.push(Pointer { offset: index as u64 * 8, target: inside, object: target as u32 });
        }
        for at in pointers * 8..pointers * 8 + plain {
            let (byte, written) = (next(), next() % 4 != 0);
            object.bytes[at] = byte;
            object.mark(at, at + 1, written);
        }
        objects.push(object);
    }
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
    let mut seed = [0; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let mut random = Random::from_seed(Seed(u64::from_le_bytes(seed)));
    if let Err(difference) = program_check(&mut random) {
        panic!("{difference}");
    }
}

/// A constant's value graph the input describes, with cycles, interior pointers, padding and every scalar, serializes
/// into read-only data that loads back equal, byte-equal at 1 and 8 threads, R-290.
pub fn serialize_constant(_bytes: &[u8]) {
    not_supported("P3")
}

/// The oracle of `from_integer_literal`, written apart from the mirror over Rust's own integer conversions: the
/// value's bits in the scalar's width, or `None` when it does not fit.
fn integer_literal_oracle(scalar: Scalar, negative: bool, magnitude: u128) -> Option<u128> {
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
        Scalar::B8 | Scalar::F32 | Scalar::F64 => None,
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
        Scalar::B8 | Scalar::F32 | Scalar::F64 => pair(&0, &0),
    }
}

const CHECK_PATH: &str = "/project/main.nl";

const CHECK_STD_PATH: &str = "/toolchain/std";

/// A module beside the checked file, `parts`, which imports it back: an input that names it checks names across files.
const CHECK_PARTS: (&str, &str) = (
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

/// What `work` gives, `None` when it reached what a later phase brings, `NotSupported` or its echo; any other panic
/// goes on, and ends the run, so an echo is always a later phase's. libFuzzer's panic hook aborts before a panic
/// unwinds, so the hook standing at the first call is kept from this function's `NotSupported` ones: caught alone, they
/// would end the fuzzer at the first input a later phase reads.
fn supported_run<Output>(work: impl FnOnce() -> Output) -> Option<Output> {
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
        Err(payload) if payload.is::<NotSupported>() || panic_is_echo(payload.as_ref()) => None,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// The input as `CHECK_PATH` beside the files of the checkout's `std/` it reaches, loaded.
fn input_load(bytes: &[u8]) -> loader::Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in std_reached(&[bytes]) {
        platform.files.write(&Path::new(CHECK_STD_PATH).join(path), text).expect("the simulated file system writes");
    }
    platform.files.write(Path::new(CHECK_PARTS.0), CHECK_PARTS.1.as_bytes()).expect("the simulated file system writes");
    platform.files.write(Path::new(CHECK_PATH), bytes).expect("the simulated file system writes");
    let layout = Layout { std: PathBuf::from(CHECK_STD_PATH), project: PathBuf::from("/project") };
    loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(CHECK_PATH))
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
/// that checks clean lowers, a file's to one module the IR verifier, LLVM's verifier and code generation accept.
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
    let Some(loaded) = supported_run(|| input_load(bytes)) else { return CheckReach::default() };
    let database = &loaded.database;
    let found = database.files().iter().copied().find(|&file| database.path(file) == Path::new(CHECK_PATH));
    let file = found.expect("the load holds its root");
    let beside = database.files().iter().copied().find(|&file| database.path(file) == Path::new(CHECK_PARTS.0));
    let diagnostics_check = |file: SourceFile, diagnostics: &[Diagnostic]| {
        for diagnostic in diagnostics {
            let labels = diagnostic.labels.iter().map(|label| label.span);
            for span in labels.chain(diagnostic.edits.iter().map(|edit| edit.span)) {
                let length = database.text(database.diagnostic_file(file, span.file)).bytes().len() as u32;
                assert!(span.start <= span.end && span.end <= length, "{diagnostic:?}");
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
    let mut reported = !loaded.import_diagnostics.is_empty();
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
        database.bodies_clean_assert();
    }
    // What uses a function, a type or an import in error has no input, so where one stands, none is due; a type's own
    // check says whether it has a layout, R-198, R-330.
    let signatures_sound = load_diagnostics.is_empty()
        && declarations.iter().all(|&declaration| {
            let Some(signature) = supported_run(|| database.declaration_signature(declaration)) else { return true };
            match signature.kind {
                SignatureKind::Error => false,
                SignatureKind::Struct(_) | SignatureKind::Union(_) => {
                    supported_run(|| database.declaration_diagnostics(declaration))
                        .is_some_and(|found| found.is_empty())
                }
                _ => signature.diagnostics.is_empty(),
            }
        });
    let mut reach = CheckReach::default();
    let mut inputs = Vec::new();
    for &declaration in &declarations {
        let waits = supported_run(|| database.body_check(declaration).waits_for.is_some()).unwrap_or(true);
        let judged = supported_run(|| {
            let mut diagnostics = database.declaration_diagnostics(declaration);
            diagnostics.extend(database.duplicate_diagnostic(declaration));
            diagnostics_check(file, &diagnostics);
            let input = function_input(database, declaration);
            let signature = database.declaration_signature(declaration);
            let is_defined =
                signature.function().is_some_and(|function| function.implementation == Implementation::Body);
            // Nothing names a function within a `const _`, and a body in error says what of its constants is.
            let is_due = is_defined
                && signatures_sound
                && diagnostics.is_empty()
                && !waits
                && declaration.owner(database).is_none()
                && database.declaration_key(declaration).name != "_";
            assert!(input.is_some() || !is_due, "a function that checked has no input to lower");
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
        let modules = [Some(inputs), of_beside].into_iter().flatten();
        let modules = modules.map(|inputs| Arc::new(backend::lower::module_lower("check", &inputs, None))).collect();
        modules_verify(modules, &TARGETS[0], "a function that checked");
    }
    reach
}

/// The names an input's queries ask about, spread over the file: each use's references walk the whole program.
const QUERY_NAMES_MAX: usize = 8;

/// The queries of R-340 over the input as a file beside the checkout's `std/`: no panic but a later phase's not
/// supported yet; every span lies in its file; a type or a name found at a place holds that place; and a name's use is
/// among its declaration's references.
pub fn query(bytes: &[u8]) {
    supported_run(|| query_run(bytes));
}

fn query_run(bytes: &[u8]) {
    let loaded = input_load(bytes);
    let database = &loaded.database;
    let Some(file) = database.file(Path::new(CHECK_PATH)) else { return };
    let within = |location: query::Location| {
        let length = database.text(location.file).bytes().len() as u32;
        assert!(location.start <= location.end && location.end <= length, "{location:?} leaves its file");
    };
    let mut places = Vec::new();
    for offset in 0..=bytes.len() as u32 {
        if let Some(found) = query::type_at(database, file, offset) {
            within(found.location);
            let held = found.location.file == file && (found.location.start..found.location.end).contains(&offset);
            assert!(held, "{found:?} does not hold {offset}");
        }
        if let Some((target, location)) = query::target_at(database, file, offset) {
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

/// An edited document answers as a fresh one, R-081: the first byte splits the rest into a document's text before and
/// after an edit, invalid UTF-8 replaced, since a client sends text. A session that opens the first and changes it by
/// the ranged change between them publishes, formats, lists symbols and offers edits as one that opens the second; no
/// job panics; and the formatting's edits give `nya format`'s text.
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
        platform.files.write(&Path::new(SESSION_STD_PATH).join(path), text).expect("the simulated file system writes");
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
        ];
        let transcript = script.run(&platform, seed);
        transcript.crash_free();
        let published: Vec<_> = transcript.publishes().filter(|params| params["uri"] == LANGUAGE_SERVER_URI).collect();
        assert_eq!(published.len(), texts.len(), "one publish a version: {published:?}");
        assert_eq!(published[texts.len() - 1]["version"], texts.len(), "the last publish is the last version's");
        (transcript.diagnostics(LANGUAGE_SERVER_URI), requests.map(|id| transcript.result(id).clone()))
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
/// and what `expand_compare` holds.
pub fn expand(bytes: &[u8]) {
    match std::panic::catch_unwind(|| expand_compare(bytes)) {
        Ok(Ok(_)) => {}
        Ok(Err(broken)) => panic!("{broken}"),
        Err(payload) if payload.downcast_ref::<NotSupported>().is_some() => {}
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// The core tree of every declaration of `source` against what it was written as: the tree's spans hold, a token the
/// user wrote has its text where its origin points, R-273, every `break` and `continue` has its target or a
/// diagnostic, every place a diagnostic names is in the text it names, the core text parses to the core tree, and the
/// body runs as it does as written, `evaluate`: one order of calls, branches and jumps for each seed, and one end, that
/// of an `else` no path may leave through among them. What only the checker finds wrong runs in the core up to there.
/// Gives how many uses and runs it covered, or what broke first.
pub fn expand_compare(source: &[u8]) -> Result<ExpandCounts, String> {
    let loaded = input_load(source);
    let database = &loaded.database;
    let file = database.file(Path::new(CHECK_PATH)).ok_or("the input is held")?;
    let constants = integer_constants(database, file);
    let user_forms = source.windows(USER_FORMS.len()).any(|text| text == USER_FORMS.as_bytes());
    let mut uses = 0;
    let mut runs = 0;
    let mut else_ends = 0;
    let mut forms = BTreeSet::new();
    let mut unread = None;
    for &declaration in &database.file_summary(file).declarations {
        let (Some(expansion), Some(expanded)) = (database.expansion(declaration), database.expanded(declaration))
        else {
            continue;
        };
        uses += expansion.uses.len() as u64;
        let written = database.declaration_syntax(declaration).ok_or("an expanded declaration has a copy")?;
        let core = &expanded.syntax;
        core.tree.spans_walk(|_| {})?;
        if expanded.origins.len() != core.tree.tokens.count() as usize {
            return Err("the origins and the tokens differ in number".to_owned());
        }
        for (index, origin) in expanded.origins.iter().enumerate().filter(|(_, origin)| origin.expansion == 0) {
            let text = core.tree.tokens.text(TokenIndex(index as u32), &core.source);
            if !written.source.get(origin.start as usize..).is_some_and(|rest| rest.starts_with(text)) {
                return Err(format!("{:?} does not stand at its origin", String::from_utf8_lossy(text)));
            }
        }
        for diagnostic in &expanded.diagnostics {
            spans_hold(diagnostic, |file| (file == FileId(0)).then_some(written.source.len()))?;
        }
        let homeless = expanded.jumps.iter().any(|jump| jump.target == SyntaxTree::ROOT);
        let quoted = core.tree.kinds.contains(&NodeKind::Quote);
        if homeless && !quoted && expanded.diagnostics.is_empty() && !expanded.incomplete {
            return Err("a jump has neither a target nor a diagnostic".to_owned());
        }
        if !expanded.diagnostics.is_empty() || expanded.incomplete {
            continue;
        }
        let mut core_text = core.source.clone();
        for discarded in (0..core.tree.count()).map(NodeIndex).filter_map(|node| discarded_block(&core.tree, node)) {
            core_text[discarded.end as usize - 1] = b' ';
        }
        let text = [b"scope main;\n\n", core_text.as_slice(), b"\n"].concat();
        if core.tree.kinds.contains(&NodeKind::Form) && !quoted {
            return Err(format!("a form is left: {}", String::from_utf8_lossy(&text)));
        }
        // The core nests deeper than the parser reads, `expand::CORE_NESTING_MAX`.
        let parsed = syntax::parse(&text, FileId(0), "main");
        if !parsed.diagnostics.iter().any(|diagnostic| diagnostic.code == Code::NestingTooDeep) {
            if parsed.has_errors() {
                let first = parsed.diagnostics.first().and_then(|diagnostic| Some((diagnostic, diagnostic.primary()?)));
                let first = first.map(|(diagnostic, label)| {
                    let rest = &text[label.span.start as usize..];
                    format!("{} at {:?}", diagnostic.message, String::from_utf8_lossy(&rest[..rest.len().min(60)]))
                });
                let first = first.unwrap_or_default();
                return Err(format!("the core does not parse, {first}: {}", String::from_utf8_lossy(&text)));
            }
            let read = parsed.slot(SyntaxTree::ROOT, 1).unwrap_or(SyntaxTree::ROOT);
            if let Some(problem) = subtrees_differ((&core.tree, SyntaxTree::ROOT), (&parsed, read)) {
                return Err(format!("{problem}: {}", String::from_utf8_lossy(&text)));
            }
        }
        for seed in 0..RUNS {
            let as_written = evaluate::body_run(&written, None, &constants, user_forms, seed);
            if matches!(as_written.end, Stop::Unsupported(_)) {
                if as_written.end != Stop::Unsupported(evaluate::NO_BODY) {
                    unread = Some(as_written.end);
                }
                break;
            }
            let in_core = evaluate::body_run(core, Some(&expanded), &constants, user_forms, seed);
            if matches!(as_written.end, Stop::Wrong(_)) {
                if !in_core.calls.starts_with(&as_written.calls) {
                    let text = String::from_utf8_lossy(&text);
                    return Err(format!("seed {seed}: as written {as_written:?}, in core {in_core:?}: {text}"));
                }
                unread = Some(as_written.end);
                break;
            }
            if (&in_core.calls, &in_core.end) != (&as_written.calls, &as_written.end) {
                let text = String::from_utf8_lossy(&text);
                return Err(format!("seed {seed}: as written {as_written:?}, in core {in_core:?}: {text}"));
            }
            runs += 1;
            else_ends += u64::from(as_written.end == Stop::ElseEnds);
            forms.extend(as_written.forms);
        }
    }
    Ok(ExpandCounts { uses, runs, else_ends, forms, unread })
}

/// How often `expand_compare` runs each body.
const RUNS: u64 = 8;

/// What `expand_compare` covered: the uses it expanded, the runs it compared, the leading words of the forms those ran,
/// how many of them ended behind an `else` that a path may not leave through, and what ended a body the evaluator does
/// not run or finds wrong, which is compared by its text and its calls up to there alone.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ExpandCounts {
    pub uses: u64,
    pub runs: u64,
    pub else_ends: u64,
    pub forms: BTreeSet<String>,
    pub unread: Option<Stop>,
}

/// The bytes of a statement that ends in a block and keeps its `;`, which the core tree alone has: the value of what
/// stood there is discarded, and nya writes no `;` behind a block, R-027.
fn discarded_block(tree: &SyntaxTree, node: NodeIndex) -> Option<Range<u32>> {
    let expression = match tree.kind(node) {
        NodeKind::ExpressionStatement => tree.slot(node, 0),
        NodeKind::Defer => tree.slot(node, 1),
        _ => None,
    };
    let is_ended = tree.tokens.kind(tree.last_token(node)) == TokenKind::Semicolon;
    expression.filter(|&it| is_ended && tree.ends_in_block(it)).map(|_| tree.byte_range(node))
}

/// Every label and edit of a diagnostic lies in the text of the file it names, whose length `length` gives.
fn spans_hold(diagnostic: &Diagnostic, length: impl Fn(FileId) -> Option<usize>) -> Result<(), String> {
    let edits = diagnostic.edits.iter().map(|edit| edit.span);
    let holds =
        |span: Span| span.start <= span.end && length(span.file).is_some_and(|length| span.end as usize <= length);
    match diagnostic.labels.iter().map(|label| label.span).chain(edits).all(holds) {
        true => Ok(()),
        false => Err(format!("a place outside the text it names: {diagnostic:?}")),
    }
}

/// The first place where two subtrees differ in a node's kind, its slots or the bytes it covers.
fn subtrees_differ(left: (&SyntaxTree, NodeIndex), right: (&SyntaxTree, NodeIndex)) -> Option<String> {
    let mut pairs = vec![(left.1, right.1)];
    let origins = [left.0.byte_range(left.1).start, right.0.byte_range(right.1).start];
    while let Some((one, other)) = pairs.pop() {
        let (kind, read) = (left.0.kind(one), right.0.kind(other));
        let slots: Vec<_> = left.0.slots(one).collect();
        let slots_read: Vec<_> = right.0.slots(other).collect();
        let same = slots.len() == slots_read.len()
            && slots.iter().zip(&slots_read).all(|(slot, read)| slot.is_some() == read.is_some());
        if kind != read || !same {
            return Some(format!("a {} of the core reads as a {}", kind.name(), read.name()));
        }
        let place = |range: Range<u32>, origin: u32| [range.start.wrapping_sub(origin), range.end.wrapping_sub(origin)];
        let mut range = left.0.byte_range(one);
        if discarded_block(left.0, one).is_some() {
            range.end = left.0.child_last(one).map_or(range.end, |block| left.0.byte_range(block).end);
        }
        let placed = place(range, origins[0]);
        if placed != place(right.0.byte_range(other), origins[1]) {
            return Some(format!("a {} of the core reads at other bytes than {placed:?}", kind.name()));
        }
        pairs.extend(slots.into_iter().flatten().zip(slots_read.into_iter().flatten()));
    }
    None
}

/// The integer constants a file declares, `const LEVEL := 3;`, by name.
fn integer_constants(database: &Database, file: SourceFile) -> BTreeMap<String, i64> {
    let integer = |declaration| {
        let syntax = database.declaration_syntax(declaration)?;
        let name = String::from_utf8_lossy(
            syntax.tree.tokens.text(syntax.tree.main_token(syntax.tree.slot(SyntaxTree::ROOT, 0)?), &syntax.source),
        );
        let value = syntax.tree.slot(SyntaxTree::ROOT, 2).filter(|&it| syntax.tree.kind(it) == NodeKind::Number)?;
        let text = syntax.tree.tokens.text(syntax.tree.main_token(value), &syntax.source);
        Some((name.into_owned(), std::str::from_utf8(text).ok()?.parse().ok()?))
    };
    database.file_summary(file).declarations.iter().filter_map(|&declaration| integer(declaration)).collect()
}

/// No panic; the module the input's seed generates verifies, and LLVM's verifier and code generation accept it, giving
/// one object. The input's first 8 bytes are the generator's seed, little endian and zero padded, the ninth its
/// function count and, by its top bit, whether the functions have more than one block, and the tenth the row of the
/// target table, R-012, code is generated for.
#[cfg(feature = "backend")]
pub fn codegen(bytes: &[u8]) {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let function_count = u64::from(bytes.get(8).copied().unwrap_or(0) % CODEGEN_FUNCTIONS_MAX + 1);
    let generate = if bytes.get(8).is_some_and(|byte| byte >> 7 == 1) { module_random_blocks } else { module_random };
    let module = generate(&mut Random::from_seed(Seed(u64::from_le_bytes(seed))), "generated", function_count);
    let target = &TARGETS[usize::from(bytes.get(9).copied().unwrap_or(0)) % TARGETS.len()];
    modules_verify(vec![Arc::new(module)], target, "generated IR");
}

/// Generates the objects of every module with nya's IR verifier and LLVM's on, panicking on the first module either
/// refuses and on any count but one object per module, or per part of a module past `MODULE_FUNCTIONS_MAX` functions.
#[cfg(feature = "backend")]
fn modules_verify(modules: Vec<Arc<Module>>, target: &Target, source: &str) {
    let parts = |module: &Arc<Module>| module.functions.len().div_ceil(MODULE_FUNCTIONS_MAX).max(1);
    let count: usize = modules.iter().map(parts).sum();
    let options = CodegenOptions { target: target.options(), verify: true, ..CodegenOptions::host() };
    let results = modules_generate(&ThreadExecutor::new(1), modules, &options);
    let generated = results.len();
    for result in results {
        if let Err(error) = result {
            panic!("code generation for {} failed on {source}: {error}", target.name);
        }
    }
    assert_eq!(generated, count, "one object for every module or part of a split one of {source}");
}

/// No panic; the shader the input's seed generates compiles in both forms, twice to the same words, and naga reads the
/// form WGSL has and finds it valid. The input's first 8 bytes are the generator's seed, little endian and zero padded,
/// the ninth how deep its regions nest and, by its top bit, whether it holds rows that trap.
#[cfg(feature = "backend")]
pub fn shader(bytes: &[u8]) {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let shape = bytes.get(8).copied().unwrap_or(0);
    let mut random = Random::from_seed(Seed(u64::from_le_bytes(seed)));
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
/// hole, a hole carrying or lacking one. The brute force is `oracle::overload_resolve` over
/// `oracle::overload_generate`'s case, the one brute-force overload answer, COMPILER_SPEC, Fuzzing. Panics naming both
/// when they disagree; returns the case's verdict.
pub fn overload(bytes: &[u8]) -> OverloadVerdict {
    match overload_compare(bytes, |resolution| resolution) {
        Ok(verdict) => verdict,
        Err(disagreement) => panic!("{disagreement}"),
    }
}

/// `overload`'s comparison with the two-pass resolver's result passed through `two_pass_hook` first, so a test plants
/// a disagreement: the case's verdict, both resolvers agreeing, or the disagreement naming both results.
pub fn overload_compare(
    _bytes: &[u8],
    _two_pass_hook: fn(Resolution) -> Resolution,
) -> Result<OverloadVerdict, String> {
    not_supported("P2")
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

    fn incomplete(&self) -> bool {
        self.import_missing || self.meta_missing.is_some()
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
    let layout = Layout { std: PathBuf::from(CHECK_STD_PATH), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1);
    let std_path = Path::new(CHECK_STD_PATH);
    let paths = [std_path.join("core.nl"), std_path.join("meta.nl"), "/project/ops.nl".into(), CHECK_PATH.into()];
    let [core, meta, library] = [core, "scope meta;\n", library].map(|text| SourceText::read(text.as_bytes().to_vec()));
    database.apply_edit(&paths, vec![core, meta, library, main]);
    database
}

/// Puts the relation back that was left out for the bridge it made: where nothing of the program is missing, the table
/// must end the run at it, as `TODO.md`'s question on bridging groups leaves it.
fn fold_bridge_refused(mut graph: GroupGraph, program: &FoldProgram) -> Result<(), String> {
    graph.tighter.extend(program.refused);
    let whole = !program.incomplete() && program.literal_bad.is_none() && program.misspelt.is_none();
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
        let host = Target::host().expect("the host is a row of the target table");
        modules_verify(vec![Arc::new(split()), Arc::new(whole)], host, "a split and a whole module");
        let mut rejected = split();
        rejected.functions[0].instructions.pop();
        let payload = std::panic::catch_unwind(|| modules_verify(vec![Arc::new(rejected)], host, "a broken module"))
            .expect_err("the verifier rejects a function without its terminator");
        let message = harness::sim::panic_message(payload.as_ref()).unwrap_or_default();
        let expected = format!("code generation for {} failed on a broken module: ", host.name);
        assert!(message.starts_with(&expected), "{message}");
    }
}
