//! Values crossing to and from C as the backend writes them, R-303: the generated signatures of `classifier.rs` as nya
//! IR built by hand, for calls into C, for nya functions that C calls and for variadic calls. On every target row each
//! LLVM declaration, definition and variadic call is held to the one the pinned clang writes for the same C, and on
//! this machine the calls run, against C that clang compiled, both sides comparing every byte a field covers.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, module_generate, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, Field, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, Value};
use fuzz::differential::{clang_link, clang_version_check, process_run};
use harness::jobs::ThreadExecutor;
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};
use nya_native::TargetOptions;
use nya_native::c_abi::{CField, CType, CTypeKind, NONE};

use super::classifier::{
    Case, FLOAT, TARGETS, Target, align_of, case_draw, clang_ir, result_leaves, top_level_split, type_split,
};

/// The classes of the scalar rows of `classifier.rs`'s table, in its order.
const CLASSES: [Class; 16] = [
    Class::Void,
    Class::B8,
    Class::U8,
    Class::U16,
    Class::U32,
    Class::U64,
    Class::U128,
    Class::S8,
    Class::S16,
    Class::S32,
    Class::S64,
    Class::S128,
    Class::F32,
    Class::F64,
    Class::Pointer,
    Class::F16,
];
/// Rows of that table: an argument after a variadic function's own is promoted to `int` or `double`.
const UNSIGNED_LONG_LONG: u32 = 5;
const INT: u32 = 9;
const DOUBLE: u32 = 13;
const POINTER: u32 = 14;
const HALF: u32 = 15;

/// The row of `void`, in `CLASSES` and in the case's table.
const VOID: u32 = 0;

/// What the IR of a case says otherwise than its C, which the comparison has to find.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Misdescribed {
    Nothing,
    /// A record's `double` as an integer of its size.
    FieldClass,
    /// A union as a struct.
    UnionMark,
    /// A field aligned by itself as one aligned by its type.
    FieldAlign,
}

/// A signature the IR can state, its types rows of the case's table.
struct Signature {
    index: usize,
    result: u32,
    parameters: Vec<u32>,
    /// Of the variadic function of the same parameters, how many are its own, one at least; the others, promoted,
    /// follow. `None` for a signature without parameters or one LLVM has no variadic call for.
    fixed: Option<u32>,
}

impl Signature {
    /// The types a variadic call passes.
    fn promoted(&self, case: &Case) -> Vec<u32> {
        let mut types = self.parameters.clone();
        let own = self.fixed.map_or(types.len(), |fixed| fixed as usize);
        for type_id in &mut types[own..] {
            *type_id = promotion(case, *type_id).unwrap_or(*type_id);
        }
        types
    }

    fn has_result(&self) -> bool {
        self.result != VOID
    }
}

/// The type C promotes an argument after a variadic function's own to.
fn promotion(case: &Case, type_id: u32) -> Option<u32> {
    let row = case.signatures.types[type_id as usize];
    match row.kind {
        CTypeKind::Bool => Some(INT),
        CTypeKind::Unsigned | CTypeKind::Signed if row.size_bytes < 4 => Some(INT),
        CTypeKind::Float if row.size_bytes == 4 => Some(DOUBLE),
        _ => None,
    }
}

fn is_record(row: CType) -> bool {
    matches!(row.kind, CTypeKind::Record | CTypeKind::Union)
}

fn fields_of(case: &Case, row: CType) -> &[CField] {
    &case.signatures.fields[row.first as usize..][..row.count as usize]
}

/// Whether a layout states the type: it has no bit-field and, where the LLVM type is compared too, no array of one
/// element, which clang gives another than the element in one case, though the same register.
fn is_stated(case: &Case, type_id: u32, is_type_compared: bool) -> bool {
    let row = case.signatures.types[type_id as usize];
    if !is_record(row) {
        return true;
    }
    fields_of(case, row).iter().all(|field| {
        let is_array_of_one = field.count == 1;
        field.bits == NONE && !(is_type_compared && is_array_of_one) && is_stated(case, field.type_id, is_type_compared)
    })
}

fn signatures_stated(case: &Case, target: &Target, is_type_compared: bool) -> Vec<Signature> {
    let mut stated = Vec::new();
    for (index, signature) in case.signatures.signatures.iter().enumerate() {
        let start = signature.parameters_start as usize;
        let parameters = &case.signatures.parameters[start..][..signature.parameters_count as usize];
        let is_type_stated = |type_id: &u32| is_stated(case, *type_id, is_type_compared);
        if is_type_stated(&signature.result) && parameters.iter().all(is_type_stated) {
            let fixed = fixed_draw(case, target, index, parameters);
            stated.push(Signature { index, result: signature.result, parameters: parameters.to_vec(), fixed });
        }
    }
    stated
}

/// How many of `parameters` are a variadic function's own, another count for each signature.
fn fixed_draw(case: &Case, target: &Target, index: usize, parameters: &[u32]) -> Option<u32> {
    // LLVM passes no `_Float16` to a variadic function there, `crates/backend/src/c_import.rs`.
    if target.triple == "aarch64-pc-windows-gnu" && parameters.contains(&HALF) {
        return None;
    }
    // C leaves `va_start` undefined after a parameter of a type it promotes.
    let may_be_last = |count: &u32| promotion(case, parameters[*count as usize - 1]).is_none();
    let counts: Vec<u32> = (1..=parameters.len() as u32).filter(may_be_last).collect();
    counts.get(index % counts.len().max(1)).copied()
}

// ------------------------------------------------------------------------------------------------------- the values

/// Marks the bytes of a value at `offset` that its fields cover, and the byte of each 80-bit `long double` that holds
/// its integer bit.
fn covered_mark(case: &Case, type_id: u32, offset: u64, covered: &mut [bool], integer_bits: &mut Vec<usize>) {
    let row = case.signatures.types[type_id as usize];
    if !is_record(row) {
        // A third lane is followed by bytes that are none of C's vector.
        let lane_size = case.signatures.types[row.first as usize].size_bytes;
        let is_long_double = row.kind == CTypeKind::LongDouble;
        let own_size = if is_long_double { case.long_double_value_bytes } else { row.size_bytes };
        let is_vector = row.kind == CTypeKind::Vector;
        let size = if is_vector { lane_size * u64::from(row.count) } else { own_size };
        covered[offset as usize..][..size as usize].fill(true);
        if is_long_double && size == 10 {
            integer_bits.push(offset as usize + 7);
        }
        return;
    }
    for field in fields_of(case, row) {
        let size = case.signatures.types[field.type_id as usize].size_bytes;
        for index in 0..u64::from(field.count.max(1)) {
            covered_mark(case, field.type_id, offset + field.offset_bits / 8 + index * size, covered, integer_bits);
        }
    }
}

/// The bytes of a value, zero where no field lies, and which of them are compared.
struct Drawn {
    bytes: Vec<u8>,
    covered: Vec<bool>,
}

/// The value of the type at place `place` of signature `signature`. No byte is above 63, so no float is a NaN, and a
/// scalar `_Bool` is 0 or 1. An 80-bit `long double` has its integer bit set, without which it is no number and LLVM
/// folds it to a NaN.
fn value_draw(case: &Case, type_id: u32, signature: usize, place: usize) -> Drawn {
    let row = case.signatures.types[type_id as usize];
    let mut random = Random::from_seed(Seed((signature * 64 + place) as u64));
    let mut covered = vec![false; row.size_bytes as usize];
    let mut integer_bits = Vec::new();
    if row.kind != CTypeKind::Void {
        covered_mark(case, type_id, 0, &mut covered, &mut integer_bits);
    }
    let limit = if row.kind == CTypeKind::Bool { 2 } else { 63 };
    let mut bytes = vec![0; covered.len()];
    for (byte, is_covered) in bytes.iter_mut().zip(&covered) {
        if *is_covered {
            *byte = random.below(limit) as u8;
        }
    }
    for byte in integer_bits {
        bytes[byte] |= 0x80;
    }
    Drawn { bytes, covered }
}

// ------------------------------------------------------------------------------------------------------------ the IR

/// A function under construction and the layouts of the case's types it holds so far.
struct Writer<'case> {
    case: &'case Case,
    misdescribed: Misdescribed,
    builder: FunctionBuilder,
    types: BTreeMap<u32, Type>,
}

impl<'case> Writer<'case> {
    /// A function of no parameters and no result.
    fn new(case: &'case Case, misdescribed: Misdescribed, symbol: SymbolIndex) -> Self {
        let builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        Self { case, misdescribed, builder, types: BTreeMap::new() }
    }

    /// A function of a signature's types.
    fn with_signature(
        case: &'case Case,
        misdescribed: Misdescribed,
        symbol: SymbolIndex,
        signature: &Signature,
    ) -> Self {
        // The builder takes the types before it holds their layouts, which get the same numbers when added again.
        let mut numbering = Self::new(case, misdescribed, symbol);
        let parameters: Vec<Type> = signature.parameters.iter().map(|type_id| numbering.ir_type(*type_id)).collect();
        let result = numbering.ir_type(signature.result);
        let builder = FunctionBuilder::new(symbol, &parameters, result);
        let mut writer = Self { case, misdescribed, builder, types: BTreeMap::new() };
        for type_id in signature.parameters.iter().chain([&signature.result]) {
            writer.ir_type(*type_id);
        }
        writer
    }

    fn ir_type(&mut self, type_id: u32) -> Type {
        if let Some(known) = self.types.get(&type_id) {
            return *known;
        }
        let row = self.case.signatures.types[type_id as usize];
        let ir_type = match row.kind {
            CTypeKind::Vector => Type::vector(CLASSES[self.scalar_row(row.first) as usize], row.count),
            CTypeKind::Record | CTypeKind::Union => self.record_type(row),
            // `ir::Layout`: bytes without fields are C's `long double`.
            CTypeKind::LongDouble => self.builder.layout_add_c(row.size_bytes, row.align_bytes, false, &[]),
            _ => Type::class(CLASSES[self.scalar_row(type_id) as usize]),
        };
        self.types.insert(type_id, ir_type);
        ir_type
    }

    fn record_type(&mut self, row: CType) -> Type {
        let case = self.case;
        let mut fields = Vec::new();
        for field in fields_of(case, row) {
            fields.push(Field {
                offset: field.offset_bits / 8,
                field_type: self.field_type(field),
                align: if self.misdescribed == Misdescribed::FieldAlign { 0 } else { field.align_bytes },
            });
        }
        let is_union = row.kind == CTypeKind::Union && self.misdescribed != Misdescribed::UnionMark;
        self.builder.layout_add_c(row.size_bytes, row.align_bytes, is_union, &fields)
    }

    fn field_type(&mut self, field: &CField) -> Type {
        let row = self.case.signatures.types[field.type_id as usize];
        let mut element = self.ir_type(field.type_id);
        if self.misdescribed == Misdescribed::FieldClass && element == Type::class(Class::F64) {
            element = Type::class(Class::U64);
        }
        if field.count == 0 {
            return element;
        }
        self.builder.layout_add(row.size_bytes * u64::from(field.count), row.align_bytes, &[(0, element)])
    }

    /// The row of a scalar's class: a target without `_Float16` has a second `float` in its row.
    fn scalar_row(&self, type_id: u32) -> u32 {
        let is_second_float = type_id == HALF && self.case.signatures.types[type_id as usize].size_bytes == 4;
        if is_second_float { FLOAT } else { type_id }
    }

    fn value(&mut self, type_id: u32, signature: usize, place: usize) -> Value {
        let drawn = value_draw(self.case, type_id, signature, place);
        let ir_type = self.ir_type(type_id);
        if type_id == POINTER {
            let word = self.builder.constant(Type::class(Class::U64), &drawn.bytes, &[]);
            return self.builder.unary(Opcode::Bitcast, ir_type, word);
        }
        self.builder.constant(ir_type, &drawn.bytes, &[])
    }

    /// The values of a signature's parameters, of the types a call passes.
    fn arguments(&mut self, types: &[u32], signature: usize) -> Vec<Value> {
        (1..).zip(types).map(|(place, type_id)| self.value(*type_id, signature, place)).collect()
    }

    fn c_address(&mut self, symbols: &mut Symbols, name: &str) -> Value {
        self.builder.address(symbols.add(SymbolKind::CFunction, name.as_bytes()))
    }

    /// Passes the address of a copy of `value` to the C function `check`.
    fn value_check(&mut self, symbols: &mut Symbols, type_id: u32, value: Value, check: &str) {
        let ir_type = self.ir_type(type_id);
        let place = self.builder.local(ir_type);
        if ir_type.as_layout().is_some() {
            self.builder.copy(ir_type, place, value);
        } else {
            self.builder.store(ir_type, place, value);
        }
        let check = self.c_address(symbols, check);
        self.builder.call_c(check, Type::VOID, &[place]);
    }

    fn finish(mut self, returned: Option<Value>) -> IrFunction {
        self.builder.return_value(returned);
        self.builder.finish()
    }
}

/// For each signature a `caller_function` and an `exported_function`; `main` calls the first ones all.
fn case_module(case: &Case, signatures: &[Signature], misdescribed: Misdescribed) -> Module {
    let mut symbols = Symbols::default();
    let mut functions = Vec::new();
    let main_symbol = symbols.add(SymbolKind::Function, b"unit.main");
    let mut main = Writer::new(case, misdescribed, main_symbol);
    for signature in signatures {
        let caller = symbols.add(SymbolKind::Function, format!("unit.call_{}", signature.index).as_bytes());
        functions.push(caller_function(Writer::new(case, misdescribed, caller), &mut symbols, signature));
        functions.push(exported_function(case, misdescribed, &mut symbols, signature));
        main.builder.call(caller, Type::VOID, &[]);
    }
    let finish = main.c_address(&mut symbols, "finish");
    main.builder.call_c(finish, Type::VOID, &[]);
    let entry = functions.len() as u32;
    functions.push(main.finish(None));
    Module { name: "unit".to_owned(), symbols, functions, entry: Some(entry) }
}

/// Calls C's `function_<n>` and `variadic_<n>`, has C check what they return, and passes C's `drive_<n>` the address of
/// `exported_<n>`.
fn caller_function(mut caller: Writer<'_>, symbols: &mut Symbols, signature: &Signature) -> IrFunction {
    let index = signature.index;
    let result = caller.ir_type(signature.result);
    let result_check = format!("check_{index}_0");

    let arguments = caller.arguments(&signature.parameters, index);
    let function = caller.c_address(symbols, &format!("function_{index}"));
    let returned = caller.builder.call_c(function, result, &arguments);
    if signature.has_result() {
        caller.value_check(symbols, signature.result, returned, &result_check);
    }

    if let Some(fixed) = signature.fixed {
        let arguments = caller.arguments(&signature.promoted(caller.case), index);
        let function = caller.c_address(symbols, &format!("variadic_{index}"));
        let returned = caller.builder.call_c_variadic(function, result, fixed, &arguments);
        if signature.has_result() {
            caller.value_check(symbols, signature.result, returned, &result_check);
        }
    }

    let drive = caller.c_address(symbols, &format!("drive_{index}"));
    let exported = caller.c_address(symbols, &format!("exported_{index}"));
    caller.builder.call_c(drive, Type::VOID, &[exported]);
    caller.finish(None)
}

/// The nya function C calls as `exported_<n>`: it has C check its parameters and returns the result's value.
fn exported_function(
    case: &Case,
    misdescribed: Misdescribed,
    symbols: &mut Symbols,
    signature: &Signature,
) -> IrFunction {
    let index = signature.index;
    let symbol = symbols.add(SymbolKind::Function, format!("unit.exported_{index}").as_bytes());
    let mut exported = Writer::with_signature(case, misdescribed, symbol, signature);
    exported.builder.c_symbol_set(symbols.add(SymbolKind::CFunction, format!("exported_{index}").as_bytes()));
    for (position, type_id) in (0..).zip(&signature.parameters) {
        let value = exported.builder.parameter(position);
        exported.value_check(symbols, *type_id, value, &format!("check_{index}_{}", position + 1));
    }
    let returned = signature.has_result().then(|| exported.value(signature.result, index, 0));
    exported.finish(returned)
}

// ------------------------------------------------------------------------------------------------------------- the C

const C_CHECKS: &str = "
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

static unsigned checks, failures;

static void check(const void *value, const unsigned char *bytes, const unsigned char *covered, unsigned long size) {
    checks++;
    for (unsigned long index = 0; index < size; index++) {
        if (covered[index] && ((const unsigned char *)value)[index] != bytes[index]) {
            failures++;
            return;
        }
    }
}

void finish(void) { printf(\"%u checks, %u failures\\n\", checks, failures); }
";

/// The C side of `case_module`, after the case's types.
fn case_source(case: &Case, signatures: &[Signature]) -> String {
    let mut source = C_CHECKS.to_owned();
    for signature in signatures {
        let side = CSide::new(case, signature);
        source.push_str(&side.checks_source());
        source.push_str(&side.function_source());
        source.push_str(&side.variadic_source());
        source.push_str(&side.drive_source());
    }
    source
}

/// The C functions of one signature. Place 0 is its result, the others its parameters in order.
struct CSide<'case> {
    case: &'case Case,
    signature: &'case Signature,
    promoted: Vec<u32>,
    /// Each parameter's declaration, `<type> value_<place>`.
    declared: Vec<String>,
}

impl<'case> CSide<'case> {
    fn new(case: &'case Case, signature: &'case Signature) -> Self {
        let name = |type_id: u32| case.names[type_id as usize].as_str();
        let places = (1..).zip(&signature.parameters);
        let declared = places.map(|(place, type_id)| format!("{} value_{place}", name(*type_id))).collect();
        Self { case, signature, promoted: signature.promoted(case), declared }
    }

    fn name(&self, type_id: u32) -> &'case str {
        &self.case.names[type_id as usize]
    }

    fn parameter_list(&self) -> String {
        if self.declared.is_empty() { "void".to_owned() } else { self.declared.join(", ") }
    }

    /// The bytes of each value and the function that checks a value against them. One that a variadic call promotes has
    /// other bytes there, so each parameter has a second check for that call.
    fn checks_source(&self) -> String {
        let mut source = String::new();
        if self.signature.has_result() {
            source.push_str(&self.check_source("0", self.signature.result, 0));
        }
        let types = self.signature.parameters.iter().zip(&self.promoted);
        for (place, (type_id, promoted)) in (1..).zip(types) {
            source.push_str(&self.check_source(&place.to_string(), *type_id, place));
            source.push_str(&self.check_source(&format!("{place}_promoted"), *promoted, place));
        }
        source
    }

    fn check_source(&self, suffix: &str, type_id: u32, place: usize) -> String {
        let index = self.signature.index;
        let drawn = value_draw(self.case, type_id, index, place);
        let bytes = drawn.bytes.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        let covered = drawn.covered.iter().map(|covered| u8::from(*covered).to_string()).collect::<Vec<_>>().join(", ");
        format!(
            "static const unsigned char bytes_{index}_{suffix}[] = {{{bytes}}};
static const unsigned char covered_{index}_{suffix}[] = {{{covered}}};
void check_{index}_{suffix}(const void *value) {{
    check(value, bytes_{index}_{suffix}, covered_{index}_{suffix}, sizeof bytes_{index}_{suffix});
}}
"
        )
    }

    /// The statements that return the result's value.
    fn return_source(&self) -> String {
        if !self.signature.has_result() {
            return String::new();
        }
        let index = self.signature.index;
        let result = self.name(self.signature.result);
        format!("    {result} result;\n    memcpy(&result, bytes_{index}_0, sizeof result);\n    return result;\n")
    }

    /// The function nya calls.
    fn function_source(&self) -> String {
        let index = self.signature.index;
        let mut checks = String::new();
        for place in 1..=self.declared.len() {
            writeln!(checks, "    check_{index}_{place}(&value_{place});").expect("a String writes");
        }
        let result = self.name(self.signature.result);
        format!("{result} function_{index}({}) {{\n{checks}{}}}\n", self.parameter_list(), self.return_source())
    }

    /// The variadic function nya calls, which reads every argument after its own by `va_arg`.
    fn variadic_source(&self) -> String {
        let Some(fixed) = self.signature.fixed else { return String::new() };
        let index = self.signature.index;
        let mut checks = String::new();
        for (place, type_id) in (1..).zip(&self.promoted) {
            if place > fixed {
                let name = self.name(*type_id);
                writeln!(checks, "    {name} value_{place} = va_arg(others, {name});").expect("a String writes");
            }
            writeln!(checks, "    check_{index}_{place}_promoted(&value_{place});").expect("a String writes");
        }
        let result = self.name(self.signature.result);
        let own = self.declared[..fixed as usize].join(", ");
        let returned = self.return_source();
        format!(
            "{result} variadic_{index}({own}, ...) {{
    va_list others;
    va_start(others, value_{fixed});
{checks}    va_end(others);
{returned}}}
"
        )
    }

    /// The function that calls nya's `exported_<n>` through the pointer nya passes.
    fn drive_source(&self) -> String {
        let index = self.signature.index;
        let result = self.name(self.signature.result);
        let mut values = String::new();
        let mut passed = Vec::new();
        for (place, declared) in (1..).zip(&self.declared) {
            writeln!(values, "    {declared};").expect("a String writes");
            writeln!(values, "    memcpy(&value_{place}, bytes_{index}_{place}, sizeof value_{place});")
                .expect("a String writes");
            passed.push(format!("value_{place}"));
        }
        let mut call = format!("exported({});\n", passed.join(", "));
        if self.signature.has_result() {
            call = format!("{result} result = {call}    check_{index}_0(&result);\n");
        }
        format!("void drive_{index}({result} (*exported)({})) {{\n{values}    {call}}}\n", self.parameter_list())
    }
}

/// The values that cross in a run: each signature's parameters and result into C and back out, and the variadic call's.
fn checks_count(signatures: &[Signature]) -> usize {
    let crossing = |signature: &Signature| {
        let values = signature.parameters.len() + usize::from(signature.has_result());
        values * (2 + usize::from(signature.fixed.is_some()))
    };
    signatures.iter().map(crossing).sum()
}

// ----------------------------------------------------------------------------------------------------- on this machine

/// What the program printed and what it prints when every value crossed.
struct Counted {
    given: String,
    expected: String,
}

/// Builds and runs a case.
fn case_run(
    platform: &Platform,
    seed: Seed,
    misdescribed: Misdescribed,
    options: &CodegenOptions,
) -> Result<Counted, String> {
    let triple = &options.target.triple;
    let target = TARGETS.iter().find(|target| target.triple == triple);
    let target = target.ok_or_else(|| format!("no C is drawn for {triple}"))?;
    let case = case_draw(seed, target);
    let signatures = signatures_stated(&case, target, false);
    let module = Arc::new(case_module(&case, &signatures, misdescribed));
    let object = module_generate(&module, options).map_err(|error| error.to_string())?;
    let source = format!("{}{}", types_of(&case), case_source(&case, &signatures));

    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("c_abi_calls")
        .join(format!("{}_{misdescribed:?}_{:?}", seed.0, options.optimization));
    let c_path = directory.join("case.c");
    let object_path = directory.join("case.o");
    let program = directory.join("case");
    platform.files.write(&c_path, source.as_bytes()).map_err(|error| format!("the C source: {error}"))?;
    platform.files.write(&object_path, &object.bytes).map_err(|error| format!("the object: {error}"))?;
    clang_link(platform, &[&c_path, &object_path], &program, &directory)?;
    let output = process_run(platform, &program, &[], &directory)?.succeeded(&program)?;
    Ok(Counted {
        given: String::from_utf8_lossy(&output).into_owned(),
        expected: format!("{} checks, 0 failures\n", checks_count(&signatures)),
    })
}

/// The C types of a case, without `classifier.rs`'s functions over them.
fn types_of(case: &Case) -> &str {
    let end = case.source.match_indices('\n').map(|(index, _)| index + 1);
    let mut starts = [0].into_iter().chain(end);
    let functions = starts.find(|start| {
        let line = case.source[*start..].lines().next().unwrap_or_default();
        line.contains(" function_0(")
    });
    &case.source[..functions.unwrap_or(case.source.len())]
}

#[test]
fn every_generated_call_carries_its_values_into_c_and_back() {
    let platform = Platform::real();
    clang_version_check(&platform).expect("the pinned clang");
    let test = SeededTest {
        target: "c_abi",
        name: "c_call::every_generated_call_carries_its_values_into_c_and_back",
        seeds_full: 8,
    };
    seeded_run(&test, |seed| {
        for options in [CodegenOptions::host(), CodegenOptions::release()] {
            let Counted { given, expected } = case_run(&platform, seed, Misdescribed::Nothing, &options)?;
            if given != expected {
                return Err(format!("{:?}: C counted {given:?}, not {expected:?}", options.optimization));
            }
        }
        Ok(())
    });
}

/// The control of the run: with a record's `double` described as an integer the program builds and C reads other
/// registers than nya wrote.
#[test]
fn a_misdescribed_field_is_found_by_the_run() {
    let platform = Platform::real();
    let run = case_run(&platform, Seed(1), Misdescribed::FieldClass, &CodegenOptions::host());
    let Counted { given, expected } = run.expect("the program builds and runs");
    let checks = expected.split(" checks").next().unwrap_or_default();
    assert!(given.starts_with(&format!("{checks} checks, ")), "every value crossed: {given}");
    assert_ne!(given, expected);
}

// ------------------------------------------------------------------------------------------------- on every target row

/// Where a value of the function `<prefix><n>` lies, by `<n>`: the result's and each parameter's LLVM type and the
/// attributes that decide it, in the lines of LLVM IR where `start`, a declaration, a definition or a call, stands
/// before the name.
fn crossing_texts(ir: &str, start: &str, prefix: &str) -> BTreeMap<usize, Vec<String>> {
    let structs: BTreeMap<&str, &str> = ir.lines().filter_map(|line| line.split_once(" = type ")).collect();
    let mut texts = BTreeMap::new();
    for line in ir.lines() {
        let Some((head, tail)) = line.split_once(&format!(" @{prefix}")) else { continue };
        let Some((_, result)) = head.split_once(start) else { continue };
        let Some((index, tail)) = tail.split_once('(') else { continue };
        let Ok(index) = index.parse::<usize>() else { continue };
        let mut text = vec![result_text(result, &structs)];
        for parameter in top_level_split(parenthesis_close(tail)) {
            text.push(parameter_text(parameter, &structs));
        }
        texts.insert(index, text);
    }
    texts
}

/// `text` up to the parenthesis that closes the one it stands in.
fn parenthesis_close(text: &str) -> &str {
    let mut depth = 1_i32;
    for (index, character) in text.char_indices() {
        depth += i32::from(character == '(') - i32::from(character == ')');
        if depth == 0 {
            return &text[..index];
        }
    }
    text
}

/// ` zeroext` or ` signext`, whichever stands among `attributes`.
fn extension_text(attributes: &str) -> &'static str {
    let has = |name: &str| attributes.split_whitespace().any(|word| word == name);
    if has("zeroext") {
        return " zeroext";
    }
    if has("signext") { " signext" } else { "" }
}

/// A result's type, its attributes and linkage before it and a call's function type behind it.
fn result_text(text: &str, structs: &BTreeMap<&str, &str>) -> String {
    const BEFORE_TYPE: [&str; 5] = ["zeroext ", "signext ", "noundef ", "dllimport ", "dso_local "];
    let mut result_type = text.trim_start();
    while let Some(rest) = BEFORE_TYPE.iter().find_map(|word| result_type.strip_prefix(word)) {
        result_type = rest;
    }
    format!("{}{}", result_leaves(result_type, structs).join(", "), extension_text(text))
}

fn parameter_text(parameter: &str, structs: &BTreeMap<&str, &str>) -> String {
    let (parameter_type, attributes) = type_split(parameter, structs);
    for mark in ["sret", "byval"] {
        if attributes.contains(&format!(" {mark}(")) {
            return format!("{parameter_type} {mark} align {}", align_of(attributes));
        }
    }
    let extension = extension_text(attributes);
    let stack_align = attributes.split_once(" alignstack(").and_then(|(_, rest)| rest.split(')').next());
    match stack_align {
        Some(bytes) => format!("{parameter_type}{extension} alignstack({bytes})"),
        None => format!("{parameter_type}{extension}"),
    }
}

/// C that makes clang declare each `function_<n>` and call each `variadic_<n>`, one argument of a type for each
/// parameter.
fn crossing_source(case: &Case, signatures: &[Signature]) -> String {
    let mut source = types_of(case).to_owned();
    for signature in signatures {
        let index = signature.index;
        let result = &case.names[signature.result as usize];
        let names: Vec<&str> =
            signature.parameters.iter().map(|type_id| case.names[*type_id as usize].as_str()).collect();
        let list = if names.is_empty() { "void".to_owned() } else { names.join(", ") };
        let passed = names.iter().map(|name| format!("*({name} *)pointer")).collect::<Vec<_>>().join(", ");
        writeln!(source, "{result} function_{index}({list});").expect("a String writes");
        writeln!(source, "void call_{index}(void *pointer) {{ (void)function_{index}({passed}); }}")
            .expect("a String writes");
        if let Some(fixed) = signature.fixed {
            let own = names[..fixed as usize].join(", ");
            writeln!(source, "{result} variadic_{index}({own}, ...);").expect("a String writes");
            writeln!(source, "void call_variadic_{index}(void *pointer) {{ (void)variadic_{index}({passed}); }}")
                .expect("a String writes");
        }
    }
    source
}

/// The LLVM IR codegen writes for a case on `triple`.
fn nya_ir(module: Module, triple: &str) -> Result<String, String> {
    let mut options = CodegenOptions { text: true, ..CodegenOptions::host() };
    options.target = TargetOptions { triple: triple.to_owned() };
    let mut ir = String::new();
    // Each part of a split module is an LLVM module of its own.
    for object in modules_generate(&ThreadExecutor::new(2), vec![Arc::new(module)], &options) {
        let object = object.map_err(|error| format!("{triple}: {error}"))?;
        ir.push_str(&object.text.unwrap_or_default());
    }
    Ok(ir)
}

/// What a comparison's error says and no other.
const DIFFERS: &str = "codegen and clang differ, nya";

/// Fails at the first function or call whose LLVM type or attributes differ from clang's.
fn case_compare(
    platform: &Platform,
    name: &str,
    target: &Target,
    case: &Case,
    misdescribed: Misdescribed,
) -> Result<(), String> {
    let triple = target.triple;
    let signatures = signatures_stated(case, target, true);
    let source = crossing_source(case, &signatures);
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_abi_crossings").join(name).join(triple);
    let clang = clang_ir(platform, &directory, target, &source)?;
    let nya = nya_ir(case_module(case, &signatures, misdescribed), triple)?;

    let clang_functions = crossing_texts(&clang, "declare ", "function_");
    let clang_calls = crossing_texts(&clang, "call ", "variadic_");
    let nya_functions = crossing_texts(&nya, "declare ", "function_");
    let nya_exported = crossing_texts(&nya, "define ", "exported_");
    let nya_calls = crossing_texts(&nya, "call ", "variadic_");
    for signature in &signatures {
        let index = signature.index;
        let compare = |kind: &str, nya: &BTreeMap<_, _>, clang: &BTreeMap<_, _>| {
            let expected: &Vec<String> = clang.get(&index).ok_or_else(|| format!("clang writes no {kind}_{index}"))?;
            let given = nya.get(&index).ok_or_else(|| format!("{triple}: codegen writes no {kind}_{index}"))?;
            if given == expected {
                return Ok(());
            }
            Err(format!("{triple}, {kind}_{index}: {DIFFERS} {given:?}, clang {expected:?}\n{source}"))
        };
        compare("function", &nya_functions, &clang_functions)?;
        compare("exported", &nya_exported, &clang_functions)?;
        if signature.fixed.is_some() {
            compare("variadic", &nya_calls, &clang_calls)?;
        }
    }
    Ok(())
}

#[test]
fn every_generated_call_is_written_as_clang_writes_it() {
    let platform = Platform::real();
    clang_version_check(&platform).expect("the pinned clang");
    let test = SeededTest {
        target: "c_abi",
        name: "c_call::every_generated_call_is_written_as_clang_writes_it",
        seeds_full: 4,
    };
    seeded_run(&test, |seed| {
        for target in &TARGETS {
            let case = case_draw(seed, target);
            case_compare(&platform, &seed.0.to_string(), target, &case, Misdescribed::Nothing)?;
        }
        Ok(())
    });
}

/// The control of the comparison: a record of the same bytes without the mark that R-303's classification reads beside
/// them differs from clang's, a union of one `float` on `riscv64` and a field aligned by itself on `aarch64`.
#[test]
fn a_layout_without_its_marks_is_found_by_the_comparison() {
    let platform = Platform::real();
    let field = |type_id, align_bytes| CField { offset_bits: 0, type_id, count: 0, bits: NONE, align_bytes };
    let controls = [
        ("riscv64-unknown-linux-gnu", CTypeKind::Union, field(FLOAT, 0), Misdescribed::UnionMark),
        ("aarch64-unknown-linux-gnu", CTypeKind::Record, field(UNSIGNED_LONG_LONG, 16), Misdescribed::FieldAlign),
    ];
    for (triple, kind, field, misdescribed) in controls {
        let target = TARGETS.iter().find(|target| target.triple == triple).expect("a target row");
        let case = Case::with_one_field(target, kind, field);
        case_compare(&platform, "control", target, &case, Misdescribed::Nothing).expect("the case itself agrees");
        let found = case_compare(&platform, "control", target, &case, misdescribed);
        let found = found.expect_err("the missing mark is found");
        assert!(found.contains(DIFFERS), "{misdescribed:?} on {triple}: {found}");
    }
}
