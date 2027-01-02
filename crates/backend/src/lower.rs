//! Lowering, COMPILER_SPEC, nya IR: a checked body to one `IrFunction`, written against the opcode table of
//! `ir/opcode.rs` and the checker's `FunctionInput` alone. An aggregate is a value of its layout as a scalar is of its
//! class: a `load` of a place gives one, no later write reaches it, and a call, a `return` and a slot's `copy` take it.
//! A place is a `ptr`, or such a value, whose bytes a `field` or a `load` reads where they are.
//!
//! A callee whose input stands in `FunctionInput::inlined` is lowered where it is called, `calls.rs`, so its traps have
//! the site of the call.
//!
//! This file walks the body's rows; `lower/` lowers them, a file for each kind: `places.rs`, `calls.rs`, `control.rs`,
//! `matching.rs`, `scalars.rs` and `vectors.rs`; `program.rs` gathers a program's modules and `shader.rs` a `@shader`
//! entry's functions. A row that a later phase brings reports not supported yet.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use frontend::check::{Conversion, Expression, FunctionInput, Shape};
use frontend::constant::{ConstantData, DataTarget, NamedKind};
use frontend::database::{Database, Declaration, FunctionCode, SourceFile, file_id};
use frontend::diagnostic::{FileId, LineIndex};
use frontend::lang::{self, Scalar};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::target::POINTER_BYTES_MAX;
use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::codegen_spirv::{BLOCK_NONE, Region, RegionKind};
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{
    Class, CleanupScope, ConstantDefinition, DataRelocation, Field, FunctionBuilder, IrFunction, Module, SymbolIndex,
    SymbolKind, Symbols, Type, Value,
};

mod calls;
mod control;
mod matching;
mod places;
mod program;
mod scalars;
mod shader;
mod test_root;
mod vectors;

pub use program::{InstancesReached, entry_reach, module_name, modules_lower, program_libraries, program_lower};
pub use scalars::opcode_of;
pub use shader::{shader_lower, spirv_compile};
pub use test_root::{TEST_FAILED, TEST_PASSED, test_root_lower, tests_reach};

/// The machine class of a scalar.
pub fn class_of(scalar: Scalar) -> Class {
    match scalar {
        // A `b1` alone is a byte, as a `b8` is.
        Scalar::B1 | Scalar::B8 => Class::B8,
        Scalar::U8 => Class::U8,
        Scalar::U16 => Class::U16,
        Scalar::U32 => Class::U32,
        Scalar::U64 => Class::U64,
        Scalar::U128 => Class::U128,
        Scalar::S8 => Class::S8,
        Scalar::S16 => Class::S16,
        Scalar::S32 => Class::S32,
        Scalar::S64 => Class::S64,
        Scalar::S128 => Class::S128,
        Scalar::F32 => Class::F32,
        Scalar::F64 => Class::F64,
    }
}

/// A module's symbols, each kind and bytes added once. Its slots are open addressing over the symbols added, a power of
/// two of them, and never iterated: a symbol's index is its place in the order of first use.
#[derive(Default)]
pub struct SymbolTable {
    pub symbols: Symbols,
    slots: Vec<SymbolSlot>,
}

/// A slot of `SymbolTable`, empty while `after_symbol`, the symbol's index and one, is 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct SymbolSlot {
    hash: u32,
    after_symbol: u32,
}
const _: () = assert!(size_of::<SymbolSlot>() == 8);

/// The slots of a table's first symbol.
const SYMBOL_SLOTS_MIN: usize = 16;

impl SymbolTable {
    pub fn add(&mut self, kind: SymbolKind, bytes: &[u8]) -> SymbolIndex {
        // A quarter of the slots stays empty, so a search ends soon.
        if self.symbols.entries.len() >= self.slots.len() / 4 * 3 {
            self.slots_double();
        }
        let hash = xxh3_64_with_seed(bytes, kind as u64) as u32;
        let mut slot = hash as usize & (self.slots.len() - 1);
        while self.slots[slot].after_symbol != 0 {
            let index = SymbolIndex(self.slots[slot].after_symbol - 1);
            if self.slots[slot].hash == hash && self.symbols.holds(index, kind, bytes) {
                return index;
            }
            slot = (slot + 1) & (self.slots.len() - 1);
        }
        let index = self.symbols.add(kind, bytes);
        self.slots[slot] = SymbolSlot { hash, after_symbol: index.0 + 1 };
        index
    }

    fn slots_double(&mut self) {
        let count = (self.slots.len() * 2).max(SYMBOL_SLOTS_MIN);
        let filled = std::mem::replace(&mut self.slots, vec![SymbolSlot::default(); count]);
        for moved in filled.into_iter().filter(|slot| slot.after_symbol != 0) {
            let mut slot = moved.hash as usize & (count - 1);
            while self.slots[slot].after_symbol != 0 {
                slot = (slot + 1) & (count - 1);
            }
            self.slots[slot] = moved;
        }
    }

    /// The symbol of a constant's own bytes, its blocks added each after those it points into.
    pub fn add_constant(&mut self, data: &ConstantData) -> SymbolIndex {
        let mut blocks: Vec<SymbolIndex> = Vec::with_capacity(data.blocks.len());
        let mut relocations = Vec::new();
        for block in &data.blocks {
            relocations.clear();
            for relocation in data.block_relocations(block) {
                let symbol = match relocation.target {
                    DataTarget::Block(index) => Some(blocks[index as usize]),
                    DataTarget::Named(index) => {
                        let named = data.named[index as usize];
                        let kind = match named.kind {
                            NamedKind::Function => SymbolKind::Function,
                            NamedKind::Constant => SymbolKind::Constant,
                        };
                        Some(self.add(kind, data.symbol_of(named).as_bytes()))
                    }
                    DataTarget::Itself => None,
                };
                relocations.push(DataRelocation { offset: relocation.offset, addend: relocation.addend, symbol });
            }
            let record = self.symbols.data_record(block.align, data.block_bytes(block), &relocations);
            blocks.push(self.add(SymbolKind::Data, &record));
        }
        *blocks.last().expect("a constant has its own bytes")
    }

    /// Has the module define the constant `name`, which the modules of the program name by its symbol.
    fn define_constant(&mut self, name: &str, data: &ConstantData) {
        let data = self.add_constant(data);
        let name = self.add(SymbolKind::Constant, name.as_bytes());
        self.symbols.constants.push(ConstantDefinition { name, data });
    }
}

/// One module of `name` from its functions' inputs, in their order; `entry` the index of the root file's `main`.
pub fn module_lower(name: &str, inputs: &[FunctionInput], entry: Option<u32>) -> Module {
    module_lower_with_constants(name, inputs, &NamedConstants::default(), entry)
}

/// The constants that one module of the program defines and every module names, R-225: each its stable symbol, a range
/// of `text`, and its value. `context` is what the program's context starts as, R-200, in a module that C enters.
#[derive(Default)]
struct NamedConstants {
    rows: Vec<NamedConstant>,
    text: String,
    context: Option<Arc<ConstantData>>,
}

struct NamedConstant {
    symbol: [u32; 2],
    data: Arc<ConstantData>,
}

const _: () = assert!(size_of::<NamedConstant>() == 16);

/// `module_lower` of a module that defines `constants` too.
fn module_lower_with_constants(
    name: &str,
    inputs: &[FunctionInput],
    constants: &NamedConstants,
    entry: Option<u32>,
) -> Module {
    let _owner = owner_enter(Owner::Lower);
    let _span = harness::probe!("lower.module", inputs.len() as u64);
    let mut table = SymbolTable::default();
    let functions: Vec<IrFunction> = inputs.iter().map(|input| function_lower(input, &mut table)).collect();
    for constant in &constants.rows {
        let [start, end] = constant.symbol;
        table.define_constant(&constants.text[start as usize..end as usize], &constant.data);
    }
    table.symbols.context = constants.context.as_ref().map(|data| table.add_constant(data));
    Module { name: name.to_owned(), symbols: table.symbols, functions, entry }
}

/// The IR hash of the function, R-017, and the bytes of its stack slots, which `function_code` answers.
pub fn function_hash(input: &FunctionInput) -> FunctionCode {
    let _owner = owner_enter(Owner::Lower);
    let mut table = SymbolTable::default();
    let lowered = function_lower_with_regions(input, &mut table, Arithmetic::Checked);
    let function = lowered.function;
    FunctionCode {
        hash: function.hash(&table.symbols).0,
        frame_bytes: function.frame_bytes(),
        defers_too_many: lowered.defers_too_many,
    }
}

/// Gives each function's trap sites their file and position, R-121: `path` as the file's diagnostics name it, and
/// `position` a function's index and an offset in its declaration's copy to a line and byte column.
pub fn module_sites_place(module: &mut Module, path: &str, position: impl Fn(usize, u32) -> (u32, u32)) {
    if module.functions.iter().all(|function| function.sites.is_empty()) {
        return;
    }
    let path = module.symbols.add(SymbolKind::Text, path.as_bytes());
    for (index, function) in module.functions.iter_mut().enumerate() {
        function.sites_place(path, |offset| position(index, offset));
    }
}

/// `module_sites_place` of a module whose functions come from several files, as a generic instance does: `position`
/// also gives each function's path.
pub fn functions_sites_place(module: &mut Module, position: impl Fn(usize, u32) -> (String, u32, u32)) {
    for index in 0..module.functions.len() {
        let Some(first) = module.functions[index].sites.first().map(|site| site.offset) else { continue };
        let path = module.symbols.add(SymbolKind::Text, position(index, first).0.as_bytes());
        module.functions[index].sites_place(path, |offset| {
            let (_, line, column) = position(index, offset);
            (line, column)
        });
    }
}

/// The files the trap sites of a program stand in, each read once however many sites it has: `path_shown` is what a trap
/// names a file by, and `files` those read so far, by `file_id`.
struct SiteFiles<'loaded, PathShown> {
    database: &'loaded Database,
    path_shown: PathShown,
    files: BTreeMap<FileId, SiteFile>,
}

struct SiteFile {
    path: String,
    lines: LineIndex,
}

impl<'loaded, PathShown> SiteFiles<'loaded, PathShown>
where
    PathShown: Fn(&Path) -> String,
{
    fn new(database: &'loaded Database, path_shown: PathShown) -> Self {
        Self { database, path_shown, files: BTreeMap::new() }
    }

    /// `module_sites_place` of a module whose functions come from several files, as a generic instance does:
    /// `declarations` holds the one each function was lowered from.
    fn sites_place(&mut self, module: &mut Module, declarations: &[Declaration]) {
        for (function, &declaration) in module.functions.iter_mut().zip(declarations) {
            if function.sites.is_empty() {
                continue;
            }
            let start = self.database.declaration_start(declaration);
            let start = start.expect("a lowered declaration stands in its file");
            let file = self.file(declaration.file(self.database));
            let path = module.symbols.add(SymbolKind::Text, file.path.as_bytes());
            function.sites_place(path, |offset| {
                let position = file.lines.position(start + offset);
                (position.line, position.column)
            });
        }
    }

    fn file(&mut self, file: SourceFile) -> &SiteFile {
        let file = file.written(self.database);
        self.files.entry(file_id(file)).or_insert_with(|| SiteFile {
            path: (self.path_shown)(self.database.path(file)),
            lines: LineIndex::new(self.database.text(file).bytes()),
        })
    }
}

/// What an integer operation does past its type's range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arithmetic {
    /// It traps, R-032.
    Checked,
    /// It wraps, and a division gives what WGSL's does: the code a `@shader` entry reaches, R-095.
    Wrapping,
}

/// A lowered function, and for a shader the regions of its blocks, `codegen_spirv::Region`, outer before inner.
/// `defers_too_many` is whether the deferred blocks passed `DEFER_ROWS_MAX` rows, and the lowering left the rest out.
struct LoweredFunction {
    function: IrFunction,
    regions: Vec<Region>,
    defers_too_many: bool,
}

/// A C function by its type alone, whose signature `c_import.rs` describes: `input` has no body.
pub fn c_signature_lower(input: &FunctionInput) -> IrFunction {
    let mut table = SymbolTable::default();
    let symbol = table.add(SymbolKind::CFunction, input.symbol.as_bytes());
    let mut layouts_own: Vec<LayoutParts> = Vec::new();
    let layouts = layouts_each(input, |layout| {
        let index = u32::try_from(layouts_own.len()).expect("a signature has under 2^32 layouts");
        layouts_own.push(layout);
        Type::layout(index)
    });
    let parameters: Vec<Type> = input.parameters.iter().map(|&parameter| ir_type(parameter, &layouts)).collect();
    let mut builder = FunctionBuilder::new(symbol, &parameters, ir_type(input.result, &layouts));
    builder.pointer_bytes_set(input.pointer_bytes);
    for layout in &layouts_own {
        layout.add_to(&mut builder);
    }
    builder.finish()
}

/// Lowers one checked function, its symbols added to `table`.
pub fn function_lower(input: &FunctionInput, table: &mut SymbolTable) -> IrFunction {
    function_lower_with_regions(input, table, Arithmetic::Checked).function
}

fn function_lower_with_regions(
    input: &FunctionInput,
    table: &mut SymbolTable,
    arithmetic: Arithmetic,
) -> LoweredFunction {
    let symbol = table.add(SymbolKind::Function, input.symbol.as_bytes());
    let _span = harness::probe!("lower", u64::from(symbol.0));
    // Their types stand in the signature, which the builder takes first.
    let mut layouts_known = BTreeMap::new();
    let mut layouts_own: Vec<LayoutParts> = Vec::new();
    let mut layout_add = |layout: LayoutParts| {
        let index = u32::try_from(layouts_own.len()).expect("a signature has under 2^32 layouts");
        layouts_own.push(layout);
        Type::layout(index)
    };
    let layouts = if input.inlined.is_empty() {
        layouts_each(input, layout_add)
    } else {
        layouts_find(input, &mut layouts_known, |layout| layout_add(layout.clone()))
    };
    let parameters: Vec<Type> = input.parameters.iter().map(|&parameter| ir_type(parameter, &layouts)).collect();
    // A parameter of `void` is no parameter of the lowered function, as its argument is none of the call.
    let passed: Vec<Type> = parameters.iter().copied().filter(|parameter| !parameter.is_void()).collect();
    let mut builder = FunctionBuilder::new(symbol, &passed, ir_type(input.result, &layouts));
    builder.pointer_bytes_set(input.pointer_bytes);
    builder.reserve(input.body.expressions.len());
    if input.takes_environment {
        builder.environment_take();
    }
    for layout in &layouts_own {
        layout.add_to(&mut builder);
    }
    let mut lowerer = Lowerer {
        input,
        table,
        builder: &mut builder,
        layouts,
        layouts_known: &mut layouts_known,
        inlined: None,
        locals: vec![Storage::Undefined; input.body.locals.len()],
        places: vec![None; input.body.places.len()],
        constant_symbols: BTreeMap::new(),
        places_computed: Vec::new(),
        cleanups: Vec::new(),
        exits: vec![None; input.body.targets.len()],
        arithmetic,
        regions: Vec::new(),
        outer_expressions: Vec::new(),
        first_operand: None,
        deferred: control::DeferredRows::default(),
    };
    let mut position = 0;
    for (local, parameter) in parameters.iter().enumerate() {
        let value = if parameter.is_void() { Value::NONE } else { lowerer.builder.parameter(position) };
        position += u32::from(!parameter.is_void());
        lowerer.local_define(local as u32, value);
    }
    lowerer.context_define();
    lowerer.body();
    harness::log!(Level::Debug, "lower.function", text = &input.symbol);
    harness::counter!("lower.expressions", input.body.expressions.len() as u64);
    let regions = std::mem::take(&mut lowerer.regions);
    let defers_too_many = lowerer.deferred.is_over;
    LoweredFunction { function: builder.finish(), regions, defers_too_many }
}

/// An aggregate as the IR lays it out: its parts each at its offset, those of a C union all at 0.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LayoutParts {
    size: u64,
    align: u32,
    is_c_union: bool,
    parts: Vec<(u64, Type)>,
}

const _: () = assert!(size_of::<LayoutParts>() == 40);

impl LayoutParts {
    fn add_to(&self, builder: &mut FunctionBuilder) -> Type {
        if !self.is_c_union {
            return builder.layout_add(self.size, self.align, &self.parts);
        }
        // Each member is aligned as its type is.
        let member = |&(offset, field_type): &(u64, Type)| Field { offset, field_type, align: 0 };
        let members: Vec<Field> = self.parts.iter().map(member).collect();
        builder.layout_add_c(self.size, self.align, true, &members)
    }
}

/// The type `add` gives each of an input's aggregates, in their order. An aggregate stands after those it holds.
fn layouts_each(input: &FunctionInput, mut add: impl FnMut(LayoutParts) -> Type) -> Vec<Type> {
    let mut layouts = Vec::with_capacity(input.aggregates.len());
    for (index, layout) in (0..).zip(&input.aggregates) {
        let element = input.storage_element(layout);
        // One without parts is C's `long double`, `ir::Layout`.
        let held = if layout.is_long_double() { &[] } else { input.aggregate_parts(layout) };
        let mut parts: Vec<(u64, Type)> = Vec::with_capacity(held.len() + usize::from(element.is_some()));
        parts.extend(held.iter().map(|&(offset, part)| (offset, ir_type(part, &layouts))));
        // An option over a niche is its payload, whose bits tell `none`, R-330: a tag beside it would be a second place
        // in a shader, whose structs have no two members at one offset.
        if input.niche(index).is_some() {
            parts[0].1 = Type::VOID;
        }
        // A storage says what it repeats: a shader has no plain bytes, `Words::shape_of`, and C passes an array in a
        // struct by what its elements are, R-303.
        if let Some(element) = element {
            parts.push((0, ir_type(element, &layouts)));
        }
        layouts.push(add(LayoutParts {
            size: layout.size,
            align: layout.align,
            is_c_union: layout.is_c_union(),
            parts,
        }));
    }
    layouts
}

/// `layouts_each` with the type of `known` for an aggregate laid out as one before it, which a function with a body in
/// the place of a call has: a value keeps its type where it goes from that body into the one around it.
fn layouts_find(
    input: &FunctionInput,
    known: &mut BTreeMap<LayoutParts, Type>,
    mut add: impl FnMut(&LayoutParts) -> Type,
) -> Vec<Type> {
    layouts_each(input, |layout| {
        if let Some(&known_type) = known.get(&layout) {
            return known_type;
        }
        let added = add(&layout);
        known.insert(layout, added);
        added
    })
}

/// The kind `meta.trap` names, of those that a program raises before its handler can report the others.
fn trap_kind_of(kind: lang::TrapKind) -> TrapKind {
    match kind {
        lang::TrapKind::Bounds => TrapKind::Bounds,
        lang::TrapKind::Overflow => TrapKind::Overflow,
        lang::TrapKind::Shift => TrapKind::Shift,
        lang::TrapKind::Division => TrapKind::Division,
        lang::TrapKind::Tag => TrapKind::Tag,
        lang::TrapKind::Limit => TrapKind::Limit,
        lang::TrapKind::Unreachable => TrapKind::Unreachable,
        lang::TrapKind::Uninitialized => TrapKind::Uninitialized,
        lang::TrapKind::Stack => TrapKind::Stack,
        // The kinds only `std` raises, with their handler's report.
        _ => harness::not_supported("P7"),
    }
}

/// A shape's IR type: its class, or its aggregate's, which `layouts` holds at its index in the input.
fn ir_type(shape: Shape, layouts: &[Type]) -> Type {
    match shape {
        Shape::Void | Shape::Never => Type::VOID,
        Shape::Scalar(scalar) => Type::class(class_of(scalar)),
        Shape::Vector(lanes) => vectors::vector_type(lanes),
        Shape::Pointer => Type::class(Class::Pointer),
        Shape::Aggregate(index) => layouts[index as usize],
    }
}

/// Where a local is: a value nothing writes or points to, or a slot in memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Storage {
    Undefined,
    Value(Value),
    Slot(Value),
}
const _: () = assert!(size_of::<Storage>() == 8);

/// A body lowered where it is called, R-121: what stands for its `return` and for its sites.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct InlinedCall {
    /// The site of the call, that of every row of the body.
    site: u32,
    /// The value its last statement returned.
    returned: Option<Value>,
    /// Where its `return`s meet, `None` for a body whose one `return` is its last statement.
    join: Option<control::Join>,
    /// The scope of the innermost `defer` live around the call.
    cleanup_scope: Option<CleanupScope>,
}

/// `outer_expressions` past `OUTER_EXPRESSIONS_NEAR` wait for their first operand, outermost first, and `first_operand`
/// is the one lowered for the expression around it, which takes it first. `deferred` counts the rows the deferred
/// blocks lowered to, which `DEFER_ROWS_MAX` bounds.
struct Lowerer<'input, 'function> {
    input: &'input FunctionInput,
    table: &'function mut SymbolTable,
    builder: &'function mut FunctionBuilder,
    /// The type of each of the input's aggregates.
    layouts: Vec<Type>,
    /// The layouts the function has, those of the bodies in the place of their calls among them.
    layouts_known: &'function mut BTreeMap<LayoutParts, Type>,
    /// The call the body stands for, `None` for the function's own.
    inlined: Option<InlinedCall>,
    /// Each local of the body.
    locals: Vec<Storage>,
    /// Each place's address once computed, so rows sharing a place evaluate its operands once.
    places: Vec<Option<Value>>,
    /// The symbol of each constant's data once added, by the constant's callee.
    constant_symbols: BTreeMap<u32, SymbolIndex>,
    /// The places computed, in order, so rows lowered again at another exit compute theirs again.
    places_computed: Vec<u32>,
    /// The `defer`s live where the lowering stands, outermost first, R-056.
    cleanups: Vec<control::Cleanup>,
    /// Where a `break` and a `continue` of each target go, once its lowering has begun.
    exits: Vec<Option<control::Exit>>,
    arithmetic: Arithmetic,
    regions: Vec<Region>,
    outer_expressions: Vec<u32>,
    first_operand: Option<LoweredOperand>,
    deferred: control::DeferredRows,
}

/// The bytes of the largest value of two words any target has: a function value's or a slice's.
const TWO_WORDS_BYTES_MAX: usize = 2 * POINTER_BYTES_MAX as usize;

/// How many expressions wait for their first operand without a call to the allocator, more than nearly every chain has.
const OUTER_EXPRESSIONS_NEAR: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct LoweredOperand {
    expression: u32,
    value: Value,
}

/// Where the paths out of a region meet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RegionExit {
    /// At the block begun after it.
    NextBlock,
    /// No path goes on from it.
    Nowhere,
}

/// A region whose blocks are being lowered, by its index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OpenRegion {
    index: usize,
}

impl Lowerer<'_, '_> {
    fn ir_type(&self, shape: Shape) -> Type {
        ir_type(shape, &self.layouts)
    }

    /// Defines the local that holds the function's own context pointer, in a body that names `context`, R-200.
    fn context_define(&mut self) {
        if let Some(local) = self.input.body.context_local {
            let context = self.builder.context();
            self.local_define(local, context);
        }
    }

    /// Opens a region at the block being lowered. Only a shader's regions are kept, since no one reads a host
    /// function's.
    fn region_open(&mut self, kind: RegionKind) -> OpenRegion {
        let index = self.regions.len();
        if self.arithmetic == Arithmetic::Wrapping {
            let start = self.builder.block_index();
            self.regions.push(Region { kind, start, end: BLOCK_NONE, merge: BLOCK_NONE, again: BLOCK_NONE });
        }
        OpenRegion { index }
    }

    /// Ends a region after the block lowered last.
    fn region_close(&mut self, open: OpenRegion, exit: RegionExit) {
        let end = self.builder.block_index() + 1;
        let Some(region) = self.regions.get_mut(open.index) else { return };
        region.end = end;
        region.merge = match exit {
            RegionExit::NextBlock => end,
            RegionExit::Nowhere => BLOCK_NONE,
        };
    }

    /// `region_close` of a block around what several paths leave for the block after it. Where one construct fills it,
    /// that one takes its exit, so no path leaves two regions at one place.
    fn region_around_close(&mut self, open: OpenRegion, exit: RegionExit) {
        self.region_close(open, exit);
        let Some(&around) = self.regions.get(open.index) else { return };
        let Some(inside) = self.regions.get_mut(open.index + 1) else { return };
        let fills = inside.start == around.start && inside.end == around.end && inside.merge == BLOCK_NONE;
        if fills && inside.kind != RegionKind::Loop {
            inside.merge = around.merge;
            self.regions.remove(open.index);
        }
    }

    /// Says that the block being lowered is where a loop goes on to its next iteration.
    fn region_repeats_here(&mut self, open: OpenRegion) {
        let again = self.builder.block_index();
        if let Some(region) = self.regions.get_mut(open.index) {
            region.again = again;
        }
    }

    /// Lowers an expression where it stands and gives the value its place wants, `Value::NONE` for one without bytes.
    /// `None` says the path ended inside it, R-060: the block has its terminator, so every row that takes operands stops
    /// at the first `None`, and what would follow is never lowered. A trap stands where a callee that promised not to
    /// return did.
    ///
    /// A chain of operators has any length and nests in its first operands, so those are lowered in a loop here, the
    /// innermost first, and take no stack of the thread.
    fn expression(&mut self, expression: u32) -> Option<Value> {
        if let Some(operand) = self.first_operand.take() {
            assert_eq!(operand.expression, expression, "an expression takes its first operand first");
            return Some(operand.value);
        }
        let mut outer_near = [expression; OUTER_EXPRESSIONS_NEAR];
        let mut outer_count = 0;
        let mut innermost = expression;
        while let Some(operand) = self.first_operand_of(innermost) {
            match outer_near.get_mut(outer_count) {
                Some(near) => *near = innermost,
                None => self.outer_expressions.push(innermost),
            }
            outer_count += 1;
            innermost = operand;
        }
        let mut value = self.expression_after_operand(innermost);
        for depth in (0..outer_count).rev() {
            let outer = match outer_near.get(depth) {
                Some(&near) => near,
                None => self.outer_expressions.pop().expect("an expression waits for the operand"),
            };
            let Some(operand) = value else { continue };
            self.first_operand = Some(LoweredOperand { expression: innermost, value: operand });
            value = self.expression_after_operand(outer);
            innermost = outer;
        }
        value
    }

    /// The operand that an expression lowers before anything of its own, where a chain of operators nests in it.
    fn first_operand_of(&self, expression: u32) -> Option<u32> {
        let body = &self.input.body;
        let written = body.expressions[expression as usize];
        if let Expression::Product { left, .. } = written {
            return Some(left);
        }
        let (Expression::Call { arguments, .. } | Expression::Intrinsic { arguments, .. }) = written else {
            return None;
        };
        body.list(arguments).first().copied()
    }

    /// `expression` where its first operand, if it has one, is lowered.
    fn expression_after_operand(&mut self, expression: u32) -> Option<Value> {
        let value = self.value_before_conversion(expression)?;
        let index = expression as usize;
        let shape = self.input.shapes[index];
        Some(match self.input.conversions[index] {
            Conversion::Same if matches!(shape, Shape::Void | Shape::Never) => Value::NONE,
            Conversion::Same => value,
            Conversion::Pointee(pointee) => self.pointee_read(value, pointee),
            Conversion::Widen(scalar) => self.widen(value, scalar),
            Conversion::Parts(to) => self.parts_convert(shape, value, to),
        })
    }

    /// An expression's value in its own type, before the conversion its place asks for.
    fn value_before_conversion(&mut self, expression: u32) -> Option<Value> {
        let index = expression as usize;
        let shape = self.input.shapes[index];
        let site = self.inlined.map_or(self.input.body.sites[index], |call| call.site);
        let value = match self.input.body.expressions[index] {
            Expression::Error => panic!("an expression the checker refused reached the lowering"),
            Expression::Integer(bits) | Expression::Float(bits) => Some(self.number(shape, bits)),
            Expression::Boolean(value) => Some(self.builder.integer(Class::B8, u128::from(value))),
            Expression::Text { start, end } => Some(self.text(shape, start, end)),
            Expression::Recast(value) => self.recast(shape, value),
            Expression::FromC(value) => self.value_from_c(shape, value, site),
            Expression::EnumValues { backing, values } => Some(self.enum_values(shape, backing, values)),
            Expression::Bytes { start, end } => Some(self.bytes_address(start, end)),
            Expression::Read(place) => self.place_read(place),
            Expression::Address(place) => self.address_of(place),
            Expression::Struct { fields } => self.struct_make(shape, fields),
            Expression::Variant { index, payload } => self.variant_make(shape, index, payload),
            Expression::Function(callee) => self.function_value(shape, callee),
            Expression::Closure { callee, environment } => self.closure_value(shape, callee, environment),
            Expression::Call { callee, arguments } => self.call(callee, arguments, site),
            Expression::CallValue { callee, arguments } => self.call_value(shape, callee, arguments),
            Expression::Intrinsic { intrinsic, arguments } => self.intrinsic(intrinsic, arguments, site),
            Expression::Element { pointer, index } => self.element(expression, pointer, index),
            Expression::Elements { elements } => self.elements_make(shape, elements),
            Expression::Lanes { parts } => self.lanes_make(shape, parts),
            Expression::LaneIndex { index, count } => self.lane_index(index, count, site),
            Expression::Product { left, right } => self.product(shape, left, right, site),
            Expression::Bit { storage, index } => self.bit_read(storage, index, site),
            Expression::BitSet { arguments } => self.bit_write(arguments, site),
            Expression::Dangling => Some(self.dangling(self.input.pointee(expression))),
            Expression::Zero => Some(self.zero(shape)),
            Expression::Fill { value, count } => self.filled(shape, value, count),
            Expression::Trap { kind, start, end } => self.trap(kind, start, end, site),
            Expression::Switch { scrutinee, arms } => self.switch_lower(shape, scrutinee, arms, site),
            Expression::Loop { block, target } => self.repeat(block, target, site),
            Expression::Block { block, target } => self.block_value(shape, block, target),
        };
        if shape == Shape::Never && !self.builder.is_terminated() {
            let outer = self.builder.site_set(site);
            self.builder.trap(TrapKind::Unreachable, None);
            self.builder.site_set(outer);
        }
        if self.builder.is_terminated() {
            return None;
        }
        value
    }

    /// A value as another type of the same bits: an enum's integer, R-037, or a pointer's address, R-327.
    fn recast(&mut self, shape: Shape, value: u32) -> Option<Value> {
        let lowered = self.expression(value)?;
        if self.wanted_shape(value) != Shape::Pointer {
            return Some(lowered);
        }
        Some(self.builder.unary(Opcode::Bitcast, self.ir_type(shape), lowered))
    }

    /// `meta.trap`, whose message is a string's bytes, R-121.
    fn trap(&mut self, kind: lang::TrapKind, start: u32, end: u32, site: u32) -> Option<Value> {
        let message = self.trap_message(start, end);
        let outer = self.builder.site_set(site);
        self.builder.trap(trap_kind_of(kind), Some(message));
        self.builder.site_set(outer);
        None
    }

    fn trap_message(&mut self, start: u32, end: u32) -> SymbolIndex {
        self.table.add(SymbolKind::Text, &self.input.body.text[start as usize..end as usize])
    }

    /// The shape of the value an expression's place wants, after its conversion.
    fn wanted_shape(&self, expression: u32) -> Shape {
        match self.input.conversions[expression as usize] {
            Conversion::Same => self.input.shapes[expression as usize],
            Conversion::Pointee(pointee) => pointee,
            Conversion::Widen(scalar) => Shape::Scalar(scalar),
            Conversion::Parts(to) => Shape::Aggregate(to),
        }
    }

    /// The expressions of a list, lowered in order, `None` once one ended the path.
    fn list(&mut self, range: [u32; 2]) -> Option<Vec<Value>> {
        let input = self.input;
        let expressions = input.body.list(range);
        let mut values = Vec::with_capacity(expressions.len());
        for &expression in expressions {
            values.push(self.expression(expression)?);
        }
        Some(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_added_once() {
        let mut table = SymbolTable::default();
        let first = table.add(SymbolKind::Text, b"hello");
        assert_eq!(table.add(SymbolKind::Text, b"hello"), first);
        assert_ne!(table.add(SymbolKind::Function, b"hello"), first);
    }

    #[test]
    fn symbols_keep_the_order_of_first_use_as_the_table_grows() {
        let mut table = SymbolTable::default();
        for round in 0..2 {
            for index in 0..1000 {
                let name = format!("symbol{index}");
                assert_eq!(table.add(SymbolKind::Text, name.as_bytes()), SymbolIndex(index), "round {round}");
            }
        }
        assert_eq!(table.symbols.entries.len(), 1000);
    }

    #[test]
    fn classes_follow_the_scalars() {
        for &scalar in Scalar::ALL {
            // One slot of `b1` alone is a byte; only a storage of them packs, R-277.
            let bits = if scalar == Scalar::B1 { 8 } else { scalar.bits() };
            assert_eq!(class_of(scalar).bits(), bits, "{scalar}");
            assert_eq!(class_of(scalar).is_signed(), scalar.is_signed(), "{scalar}");
        }
    }
}
