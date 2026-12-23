//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[cfg(feature = "backend")]
use backend::codegen_llvm::{CodegenError, CodegenOptions, modules_generate};
#[cfg(feature = "backend")]
use backend::ir::VerifyError;
use frontend::database::{Database, DeclarationSyntax, SourceFile, SourceText};
use frontend::diagnostic::Code;
use frontend::lang::{self, Integer, LiteralError, Scalar};
use frontend::loader::{self, Layout};
use harness::crash::{NotSupported, not_supported};
use harness::jobs::SimulatedExecutor;
#[cfg(feature = "backend")]
use harness::jobs::ThreadExecutor;
#[cfg(feature = "backend")]
use harness::sim::Random;
use harness::sim::Seed;
use harness::sim::{Faults, FileSystem, Platform, RealFileSystem};

use crate::oracle::{Associates, ChainError, ChainRole, ChainToken, GroupGraph, precedence_climb};

#[cfg(feature = "backend")]
use crate::executors::LoweringBug;
#[cfg(feature = "backend")]
use crate::generate_ir::module_random;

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
    let edit = edited.apply_edit(&[PathBuf::from(INCREMENTAL_PATH)], vec![SourceText::read(after.to_vec())]);
    assert!(edit.added.is_empty(), "an edit of a held path adds no file");
    let (fresh, fresh_file) = database_fresh(after);
    let new = declarations_seen(&fresh, fresh_file);
    assert_eq!(declarations_seen(&edited, file), new, "the edited database's declarations are the fresh ones");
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

/// Each native mirror of a language item equals its hand-written oracle and, from P5, its interpreted `std` body, R-401:
/// `language_item_against` with each oracle that has landed, the hand-written one until P5.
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
/// the next 16 bytes' value, little endian, so the bounds are met.
fn language_item_hand_written(bytes: &[u8]) {
    let byte = |index: usize| bytes.get(index).copied().unwrap_or(0);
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
    /// The macro use as written, `io.print_line`, or the constant evaluated, `TOTAL`.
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

/// A value graph the input describes and a copy with its allocations relabelled encode equally, R-289.
pub fn canonical_encoding(_bytes: &[u8]) {
    not_supported("P3")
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
        Scalar::B8 => None,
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
        Scalar::B8 => pair(&0, &0),
    }
}

const CHECK_PATH: &str = "/project/main.nl";

const CHECK_STD_PATH: &str = "/toolchain/std";

/// The checkout's `std/` files, read once.
fn std_files() -> &'static [(PathBuf, Vec<u8>)] {
    static FILES: OnceLock<Vec<(PathBuf, Vec<u8>)>> = OnceLock::new();
    FILES.get_or_init(|| {
        let files = RealFileSystem::new();
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
        let mut found: Vec<(PathBuf, Vec<u8>)> = files
            .read_dir(&directory)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| {
                let name = path.file_name()?.to_owned();
                Some((Path::new(CHECK_STD_PATH).join(name), files.read(&path).ok()?))
            })
            .collect();
        found.sort();
        found
    })
}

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

/// The checker over the input as a file beside the checkout's `std/`: no panic but a later phase's not supported
/// yet; every diagnostic points inside its file; and every function that checks clean lowers to IR the verifier
/// accepts, one module per file.
pub fn check(bytes: &[u8]) {
    let ran = std::panic::catch_unwind(|| check_run(bytes));
    if let Err(payload) = ran
        && payload.downcast_ref::<NotSupported>().is_none()
    {
        std::panic::resume_unwind(payload);
    }
}

fn check_run(bytes: &[u8]) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in std_files() {
        platform.files.write(path, text).expect("the simulated file system writes");
    }
    platform.files.write(Path::new(CHECK_PATH), bytes).expect("the simulated file system writes");
    let layout = Layout { std: PathBuf::from(CHECK_STD_PATH), project: PathBuf::from("/project") };
    let loaded = loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(CHECK_PATH));
    let database = &loaded.database;
    for &file in database.files() {
        let length = database.text(file).bytes().len() as u32;
        for diagnostic in database.file_check_diagnostics(file) {
            for label in &diagnostic.labels {
                assert!(label.span.start <= label.span.end && label.span.end <= length, "{diagnostic:?}");
            }
        }
    }
    #[cfg(feature = "backend")]
    for &file in database.files() {
        let inputs: Vec<_> = database
            .file_summary(file)
            .declarations
            .iter()
            .filter_map(|&declaration| database.function_input(declaration))
            .collect();
        let module = backend::lower::module_lower("check", &inputs, None);
        if let Err(error) = backend::ir::module_verify(&module) {
            panic!("a function that checked lowers to IR the verifier refuses: {error}");
        }
    }
}

/// No panic; the module the input's seed generates verifies, and LLVM's verifier and code generation accept it, giving
/// one object. The input's first 8 bytes are the generator's seed, little endian and zero padded, the ninth its
/// function count.
#[cfg(feature = "backend")]
pub fn codegen(bytes: &[u8]) {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let function_count = u64::from(bytes.get(8).copied().unwrap_or(0) % CODEGEN_FUNCTIONS_MAX + 1);
    let module = module_random(&mut Random::from_seed(Seed(u64::from_le_bytes(seed))), "generated", function_count);
    let options = CodegenOptions { verify: true, ..CodegenOptions::host() };
    let results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options);
    assert_eq!(results.len(), 1, "one object for the module");
    for result in results {
        if let Err(error) = result {
            panic!("code generation failed on generated IR: {error}");
        }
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
/// hole, a hole carrying or lacking one. The brute force is `oracle::overload_resolve` over `oracle::overload_generate`'s
/// case, the one brute-force overload answer, COMPILER_SPEC, Fuzzing. Panics naming both when they disagree; returns
/// the case's verdict.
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
const FOLD_OPERANDS: [&str; FOLD_OPERANDS_MAX as usize] = ["a", "b", "c", "d", "e", "f", "g", "h"];
const FOLD_UNGROUPED_PREFIX: &str = "~";
const FOLD_UNGROUPED_POSTFIX: &str = "!";

/// The choices an input makes, one byte each, 0 past its end.
struct Choices<'bytes>(std::slice::Iter<'bytes, u8>);

impl Choices<'_> {
    fn below(&mut self, bound: u64) -> usize {
        (u64::from(self.0.next().copied().unwrap_or(0)) % bound) as usize
    }
}

/// A graph whose relations all lead from an earlier group to a later one, so none closes a cycle.
fn fold_graph(choices: &mut Choices<'_>) -> GroupGraph {
    let count = 1 + choices.below(FOLD_GROUPS_MAX);
    let associativities =
        (0..count).map(|_| [Associates::Left, Associates::Right, Associates::None][choices.below(3)]).collect();
    let pairs = (0..count).flat_map(|from| (from + 1..count).map(move |to| [from, to]));
    let tighter = pairs.filter(|_| choices.below(2) == 0).collect();
    GroupGraph { associativities, tighter }
}

/// A chain over the graph's operators, `not` in `not_group`, and its text, each token at its start.
fn fold_chain(choices: &mut Choices<'_>, groups: usize, not_group: usize) -> (Vec<ChainToken>, String) {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let operands = 2 + choices.below(FOLD_OPERANDS_MAX - 1);
    for (index, operand) in FOLD_OPERANDS.iter().enumerate().take(operands) {
        let mut push = |written: &'static str, role: ChainRole, group: Option<usize>| {
            tokens.push(ChainToken { text: written, start: text.len() as u32, role, group });
            text.push_str(written);
            if written == "not" {
                text.push(' ');
            }
        };
        if choices.below(8) == 1 {
            push("not", ChainRole::Prefix, Some(not_group));
        }
        match choices.below(8) {
            1 => {
                let group = choices.below(groups as u64);
                push(FOLD_UNARIES[group], ChainRole::Prefix, Some(group));
            }
            2 => push(FOLD_UNGROUPED_PREFIX, ChainRole::Prefix, None),
            _ => {}
        }
        push(operand, ChainRole::Operand, None);
        match choices.below(8) {
            1 => {
                let group = choices.below(groups as u64);
                push(FOLD_UNARIES[group], ChainRole::Postfix, Some(group));
            }
            2 => push(FOLD_UNGROUPED_POSTFIX, ChainRole::Postfix, None),
            _ => {}
        }
        if index + 1 < operands {
            text.push(' ');
            let group = choices.below(groups as u64);
            tokens.push(ChainToken {
                text: FOLD_INFIXES[group],
                start: text.len() as u32,
                role: ChainRole::Infix,
                group: Some(group),
            });
            text.push_str(FOLD_INFIXES[group]);
            text.push(' ');
        }
    }
    (tokens, text)
}

/// The prelude that declares the graph's groups and their operators; `planted` is the graph its literal states.
fn fold_prelude(planted: &GroupGraph, not_group: usize) -> String {
    let mut text = "scope core;\n\nconst meta := scope \"std/meta\";\n\n".to_owned();
    text.push_str("pub const PRECEDENCE := meta.precedence_groups(.{\n");
    let mut heads = format!("@precedence(.g{not_group}) pub const (not _): fn(value: b8) -> b8;\n");
    for (group, associates) in planted.associativities.iter().enumerate() {
        // A relation of an even first group is written from below, so both fields are read.
        let named = |higher: bool| -> String {
            let [own, other] = if higher { [0, 1] } else { [1, 0] };
            let relations = planted.tighter.iter().filter(|relation| (relation[0] % 2 == 1) == higher);
            relations
                .filter(|relation| relation[own] == group)
                .map(|relation| format!(".g{}, ", relation[other]))
                .collect()
        };
        let associativity = match associates {
            Associates::Left => "left",
            Associates::Right => "right",
            Associates::None => "none",
        };
        text.push_str(&format!(
            "    .g{group} = .{{ higher_than = .{{ {}}}, lower_than = .{{ {}}}, associativity = .{associativity} }},\n",
            named(true),
            named(false)
        ));
        let (infix, unary) = (FOLD_INFIXES[group], FOLD_UNARIES[group]);
        for name in [format!("(_ {infix} _)"), format!("({unary} _)"), format!("(_ {unary})")] {
            heads.push_str(&format!("@precedence(.g{group}) pub const {name}: fn(value: b8) -> b8;\n"));
        }
    }
    text.push_str("});\n");
    text + &heads
}

/// The fold target's comparison over the chains and group graph `bytes` generates, with `plant` put into the fold:
/// the number of chains folded and checked against precedence climbing over the same graph, or the first chain whose
/// trees differ, R-269. The fold reads the graph from the source of a prelude, so a plant is a literal stating
/// another graph than the reference climbs.
pub fn fold_compare(bytes: &[u8], plant: Option<Plant>) -> Result<u64, String> {
    let mut choices = Choices(bytes.iter());
    let graph = fold_graph(&mut choices);
    let groups = graph.associativities.len();
    let not_group = choices.below(groups as u64);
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
            planted.tighter.pop();
        }
        // The other plants are of the other targets.
        Some(Plant::HygieneCallerCaptures | Plant::ExpansionAndEager) | None => {}
    }
    let prefix = "const value := fn() -> b8 { return ";
    let chains: Vec<(Vec<ChainToken>, String)> =
        (0..1 + choices.below(FOLD_CHAINS_MAX)).map(|_| fold_chain(&mut choices, groups, not_group)).collect();
    let mut source = "scope main;\n\n".to_owned();
    for (_, text) in &chains {
        source.push_str(&format!("{prefix}{text}; }};\n"));
    }
    let layout = Layout { std: PathBuf::from(CHECK_STD_PATH), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1);
    let paths = ["core.nl", "meta.nl"].map(|name| Path::new(CHECK_STD_PATH).join(name));
    let texts = [fold_prelude(&planted, not_group), "scope meta;\n".to_owned(), source];
    let paths = [paths.to_vec(), vec![PathBuf::from(CHECK_PATH)]].concat();
    database.apply_edit(&paths, texts.map(|text| SourceText::read(text.into_bytes())).to_vec());
    for &file in database.files() {
        let diagnostics = database.file_diagnostics(file);
        assert!(diagnostics.is_empty(), "{} parses: {diagnostics:?}", database.path(file).display());
    }
    let problems = database.precedence_table().problems().to_vec();
    assert!(problems.is_empty(), "the generated graph joins: {problems:?}");
    let main = database.file(Path::new(CHECK_PATH)).expect("main.nl is held");
    let declarations = database.file_summary(main).declarations.clone();
    for ((tokens, text), &declaration) in chains.iter().zip(&declarations) {
        let syntax = database.declaration_syntax(declaration).expect("the declaration is main.nl's");
        let folded = database.expression_fold(declaration);
        let root = folded.chains.first().and_then(|chain| chain.root);
        let found = match (root, folded.diagnostics.as_slice()) {
            (Some(root), []) => Ok(folded.text(&syntax, root)),
            (None, [diagnostic]) => {
                let start = diagnostic.primary().map_or(0, |label| label.span.start) - prefix.len() as u32;
                match diagnostic.code {
                    Code::ChainInvalid => Err(ChainError::NoChain(start)),
                    Code::ParenthesesNeeded => Err(ChainError::Parentheses(start)),
                    code => return Err(format!("`{text}` gives {code}: {diagnostic:?}")),
                }
            }
            (root, diagnostics) => return Err(format!("`{text}` gives {root:?} and {diagnostics:?}")),
        };
        let climbed = precedence_climb(&graph, tokens);
        if found != climbed {
            return Err(format!("`{text}` over {graph:?} folds to {found:?}, precedence climbing gives {climbed:?}"));
        }
    }
    Ok(chains.len() as u64)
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
