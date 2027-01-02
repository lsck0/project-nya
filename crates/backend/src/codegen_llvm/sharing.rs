//! What the LLVM modules of a build share, R-069: which small functions each takes a copy of, so the calls to them
//! inline without ThinLTO, and, in an optimized build, which functions only their own LLVM module names, so LLVM may
//! change or drop them. It is read from the program's nya IR before any LLVM module is written, so it is the same at
//! any thread count. `parts_share` goes from the build's modules to the `PartSharing` of each part:
//!
//! 1. `names_collect` lists the definitions other modules may name by their names' hashes.
//! 2. `symbols_resolve` finds the definition each symbol of each module names.
//! 3. `part_reach` follows the names in a part's code and in its constants' data to the definitions it copies and
//!    those it calls elsewhere, those that its copies name included.
//! 4. `uses_merge` joins what all parts do with each definition, the one step that is serial.
//! 5. `part_sharing` gives a part its copies and the linkage of each function of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use harness::crash::PanicRecord;
use harness::jobs::{Executor, map};
use xxhash_rust::xxh3::xxh3_64;

use super::{CodegenError, CodegenOptions, ModulePart, OrderedModule, STD_COPIED_INSTRUCTIONS_MAX, module_split};
use crate::ir::opcode::Opcode;
use crate::ir::{IrFunction, Module, SymbolIndex, SymbolKind, Symbols, YIELD_SYMBOL};

/// What the symbols of the functions of `std` and of the prelude begin with, R-025.
const STD_PREFIXES: [&[u8]; 2] = [b"std.", b"language."];

/// A function another LLVM module takes a copy of, with the module that defines it.
pub(super) struct CopiedFunction {
    pub(super) module: Arc<OrderedModule>,
    /// Its index in that module.
    pub(super) function: u32,
}

const _: () = assert!(size_of::<CopiedFunction>() == 16);

/// Which modules may name a function that one defines, R-069.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SymbolLinkage {
    /// Every module.
    External,
    /// Every module, each through a definition of its own that is the same.
    Copied,
    /// The one that defines it.
    Internal,
}

const _: () = assert!(size_of::<SymbolLinkage>() == 1);

/// What one LLVM module takes and how it links the functions of its own.
#[derive(Default)]
pub(super) struct PartSharing {
    /// The functions of other LLVM modules it holds a copy of, in the order of the modules.
    pub(super) copies: Vec<CopiedFunction>,
    /// The linkage of each function of its own, in the part's order; empty where all are external.
    pub(super) linkages: Vec<SymbolLinkage>,
}

/// What a build shares, `CodegenOptions`' two settings of these names.
#[derive(Clone, Copy)]
pub(super) struct SharingRule {
    links_internal: bool,
    copied_instructions_max: Option<u32>,
}

impl SharingRule {
    pub(super) fn from_options(options: &CodegenOptions) -> Self {
        Self { links_internal: options.links_internal, copied_instructions_max: options.copied_instructions_max }
    }
}

/// The sharing of each of `parts`, whose modules `modules` holds, or the record of a job that panicked. Only a build
/// that links functions as internal reads who names one; in every other a function's linkage follows from the function
/// alone, so an edit of another file leaves the object as it is.
pub(super) fn parts_share(
    executor: &dyn Executor,
    modules: Vec<Arc<OrderedModule>>,
    parts: &[Arc<ModulePart>],
    rule: SharingRule,
) -> Result<Vec<PartSharing>, PanicRecord> {
    let _span = harness::probe!("codegen.share", parts.len() as u64);
    let names = Arc::new(names_collect(executor, &modules, rule)?);
    let program = Arc::new(symbols_resolve(executor, modules, names, rule)?);

    let reaching = program.clone();
    let work = Arc::new(move |part: Arc<ModulePart>| part_reach(&reaching, &part));
    let reaches = map(executor, parts.to_vec(), work).into_iter().collect::<Result<Vec<_>, _>>()?;

    let uses = uses_merge(&program, &reaches);
    let work = Arc::new(move |(part, reach): (Arc<ModulePart>, Reach)| part_sharing(&program, &uses, &part, reach));
    map(executor, parts.iter().cloned().zip(reaches).collect(), work).into_iter().collect()
}

// --------------------------------------------------------------------------------------------- what may be copied

fn is_of_std(name: &[u8]) -> bool {
    STD_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// Whether the modules that name the module's function copy it, R-069: a small one of `std` or the prelude, or of any
/// scope in a build that has a `copied_instructions_max`, but never the one `yield` calls, which LLVM sees no body of.
fn is_copied(ordered: &OrderedModule, function: u32, copied_instructions_max: Option<u32>) -> bool {
    let name = ordered.module.function_name(function);
    if name == YIELD_SYMBOL.as_bytes() {
        return false;
    }
    let max = if is_of_std(name) { Some(STD_COPIED_INSTRUCTIONS_MAX) } else { copied_instructions_max };
    let Some(max) = max else { return false };
    ordered.module.functions.get(function as usize).is_some_and(|function| is_small(function, max))
}

/// Whether a function has at most `max` instructions, its traps not counted: one ends the program and costs a path that
/// goes on nothing.
fn is_small(function: &IrFunction, max: u32) -> bool {
    let counted = function.instructions.iter().filter(|instruction| instruction.opcode != Opcode::Trap);
    counted.take(max as usize + 1).count() <= max as usize
}

// ---------------------------------------------------------------------------------------------- definitions by name

/// Where a function of the program is defined: its module's index and its own in the module.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct FunctionPlace {
    module: u32,
    function: u32,
}

const _: () = assert!(size_of::<FunctionPlace>() == 8);

/// A definition under the hash of its name, by which a list of them is sorted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct NamedPlace {
    hash: u64,
    place: FunctionPlace,
}

const _: () = assert!(size_of::<NamedPlace>() == 16);

/// The lists the definitions are split into by their names' hashes, each filled by its own job.
const NAME_LISTS: usize = 64;

fn name_list(hash: u64) -> usize {
    hash as usize % NAME_LISTS
}

/// The definitions other modules may name.
struct Names {
    modules: Vec<Arc<OrderedModule>>,
    /// `NAME_LISTS` lists, each sorted.
    lists: Vec<Vec<NamedPlace>>,
}

impl Names {
    fn find(&self, name: &[u8]) -> Option<FunctionPlace> {
        let hash = xxh3_64(name);
        let list = self.lists.get(name_list(hash))?;
        let start = list.partition_point(|known| known.hash < hash);
        let same_hash = list[start..].iter().take_while(|known| known.hash == hash);
        let mut places = same_hash.map(|known| known.place);
        places.find(|place| self.modules[place.module as usize].module.function_name(place.function) == name)
    }
}

/// The definitions of `modules` that others may name: all where one that none names is internal, else the copied ones.
fn names_collect(
    executor: &dyn Executor,
    modules: &[Arc<OrderedModule>],
    rule: SharingRule,
) -> Result<Names, PanicRecord> {
    let items = (0..).zip(modules.iter().cloned()).collect();
    let work = Arc::new(move |(module, ordered): (u32, Arc<OrderedModule>)| {
        let mut lists = vec![Vec::new(); NAME_LISTS];
        for &function in &ordered.order {
            if !rule.links_internal && !is_copied(&ordered, function, rule.copied_instructions_max) {
                continue;
            }
            let hash = xxh3_64(ordered.module.function_name(function));
            lists[name_list(hash)].push(NamedPlace { hash, place: FunctionPlace { module, function } });
        }
        lists
    });
    let by_module = map(executor, items, work).into_iter().collect::<Result<Vec<_>, _>>()?;
    let work = Arc::new(move |list: usize| {
        let mut names: Vec<NamedPlace> = by_module.iter().flat_map(|lists| lists[list].iter().copied()).collect();
        names.sort_unstable();
        names
    });
    let lists = map(executor, (0..NAME_LISTS).collect(), work).into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(Names { modules: modules.to_vec(), lists })
}

/// The program's modules and, of each module's symbols, the definition each one names.
struct Program {
    modules: Vec<Arc<OrderedModule>>,
    /// By module, then by symbol: `None` for a text, a C function and a function no module shares.
    symbols: Vec<Vec<Option<FunctionPlace>>>,
    /// The function every `yield` calls, R-350, where the program defines it.
    yield_function: Option<FunctionPlace>,
    /// Whether a module has the entry. Without one the modules are a part of a program, whose rest may name any
    /// function.
    is_whole: bool,
    rule: SharingRule,
}

impl Program {
    fn function(&self, place: FunctionPlace) -> Option<&IrFunction> {
        self.modules.get(place.module as usize)?.module.functions.get(place.function as usize)
    }

    fn is_copied(&self, place: FunctionPlace) -> bool {
        is_copied(&self.modules[place.module as usize], place.function, self.rule.copied_instructions_max)
    }
}

/// Finds the definition each symbol of each module names.
fn symbols_resolve(
    executor: &dyn Executor,
    modules: Vec<Arc<OrderedModule>>,
    names: Arc<Names>,
    rule: SharingRule,
) -> Result<Program, PanicRecord> {
    let yield_function = names.find(YIELD_SYMBOL.as_bytes());
    let work = Arc::new(move |ordered: Arc<OrderedModule>| {
        let symbols = &ordered.module.symbols;
        let mut places = Vec::with_capacity(symbols.entries.len());
        for symbol in &symbols.entries {
            let name = symbols.symbol_bytes(*symbol);
            // Where neither setting asks for more, the names known are those of `std` and the prelude alone.
            let may_be_known = rule.links_internal || rule.copied_instructions_max.is_some() || is_of_std(name);
            let is_sought = symbol.kind == SymbolKind::Function && may_be_known;
            places.push(if is_sought { names.find(name) } else { None });
        }
        places
    });
    let symbols = map(executor, modules.clone(), work).into_iter().collect::<Result<Vec<_>, _>>()?;
    let is_whole = modules.iter().any(|ordered| ordered.module.entry.is_some());
    Ok(Program { modules, symbols, yield_function, is_whole, rule })
}

// ----------------------------------------------------------------------------------------------- what a part names

/// The definitions outside an LLVM module that its code names.
#[derive(Default)]
struct Reach {
    /// The small ones, which it copies.
    copied: BTreeSet<FunctionPlace>,
    /// The others, which it calls where they are.
    called: BTreeSet<FunctionPlace>,
}

/// Follows the names in the part's code and its constants' data, and in those of what it copies.
fn part_reach(program: &Program, part: &ModulePart) -> Reach {
    let module = part.module_index;
    let own: BTreeSet<u32> = part.functions().iter().copied().collect();
    let mut reach = Reach::default();
    // A block of data is a symbol of the module that names it.
    let mut blocks_met: BTreeMap<u32, BTreeSet<SymbolIndex>> = BTreeMap::new();
    let mut waiting: Vec<FunctionPlace> = own.iter().map(|&function| FunctionPlace { module, function }).collect();
    let mut place_reach = |waiting: &mut Vec<FunctionPlace>, place: Option<FunctionPlace>| {
        let is_own = |place: &FunctionPlace| place.module == module && own.contains(&place.function);
        let Some(place) = place.filter(|place| !is_own(place)) else { return };
        if !program.is_copied(place) {
            reach.called.insert(place);
        } else if reach.copied.insert(place) {
            waiting.push(place);
        }
    };
    let named_place =
        |module: u32, symbol: SymbolIndex| program.symbols[module as usize].get(symbol.0 as usize).copied().flatten();
    let symbols = &program.modules[module as usize].module.symbols;
    // The C functions of the part copy what the context starts as, which names functions too.
    for data in part.constants().iter().map(|constant| constant.data).chain(symbols.context) {
        symbols.names_through_data(data, blocks_met.entry(module).or_default(), |named| {
            place_reach(&mut waiting, named_place(module, named));
        });
    }
    while let Some(naming) = waiting.pop() {
        let Some(function) = program.function(naming) else { continue };
        let symbols = &program.modules[naming.module as usize].module.symbols;
        function_names(function, symbols, blocks_met.entry(naming.module).or_default(), |named| {
            let place = match named {
                Named::Symbol(symbol) => named_place(naming.module, symbol),
                Named::Yield => program.yield_function,
            };
            place_reach(&mut waiting, place);
        });
    }
    reach
}

/// What a function's code names.
enum Named {
    Symbol(SymbolIndex),
    /// The function `yield` calls, which no symbol of the module names.
    Yield,
}

/// Calls `found` with what the function's calls, constants and yields name, and with what the blocks of data its
/// constants name point to, none of `blocks_met` followed again.
fn function_names(
    function: &IrFunction,
    symbols: &Symbols,
    blocks_met: &mut BTreeSet<SymbolIndex>,
    mut found: impl FnMut(Named),
) {
    for instruction in &function.instructions {
        match instruction.opcode {
            Opcode::Call | Opcode::TailCall => found(Named::Symbol(SymbolIndex(instruction.operands[0]))),
            Opcode::Yield => found(Named::Yield),
            Opcode::Const => {
                let Some(constant) = function.constant(instruction.operands[0]) else { continue };
                for (_, symbol) in constant.relocation_pairs() {
                    symbols.names_through_data(symbol, blocks_met, |named| found(Named::Symbol(named)));
                }
            }
            _ => {}
        }
    }
}

// ----------------------------------------------------------------------------------------------- what a part shares

/// What other LLVM modules do with a definition.
#[derive(Clone, Copy, Default)]
struct Uses {
    is_copied: bool,
    is_called: bool,
}

const _: () = assert!(size_of::<Uses>() == 2);

/// What other LLVM modules do with each definition, by module and function; nothing where no function is internal,
/// since a function's linkage then follows from the function alone.
fn uses_merge(program: &Program, reaches: &[Reach]) -> Vec<Vec<Uses>> {
    if !program.rule.links_internal {
        return Vec::new();
    }
    let function_counts = program.modules.iter().map(|ordered| ordered.module.functions.len());
    let mut uses: Vec<Vec<Uses>> = function_counts.map(|count| vec![Uses::default(); count]).collect();
    for reach in reaches {
        for place in &reach.copied {
            uses[place.module as usize][place.function as usize].is_copied = true;
        }
        for place in &reach.called {
            uses[place.module as usize][place.function as usize].is_called = true;
        }
    }
    uses
}

fn part_sharing(program: &Program, uses: &[Vec<Uses>], part: &ModulePart, reach: Reach) -> PartSharing {
    let mut sharing = PartSharing::default();
    for place in reach.copied {
        let module = program.modules[place.module as usize].clone();
        sharing.copies.push(CopiedFunction { module, function: place.function });
    }
    for &function in part.functions() {
        let place = FunctionPlace { module: part.module_index, function };
        sharing.linkages.push(function_linkage(program, uses, place));
    }
    sharing
}

/// How the module that defines a function links it.
fn function_linkage(program: &Program, uses: &[Vec<Uses>], place: FunctionPlace) -> SymbolLinkage {
    if !program.rule.links_internal {
        return if program.is_copied(place) { SymbolLinkage::Copied } else { SymbolLinkage::External };
    }
    let used = uses[place.module as usize][place.function as usize];
    if !program.is_whole || used.is_called {
        return SymbolLinkage::External;
    }
    if used.is_copied { SymbolLinkage::Copied } else { SymbolLinkage::Internal }
}

/// A program ready for the walk over what its modules share, for the bench that counts the walk without LLVM.
pub struct SharingWalk {
    modules: Vec<Arc<OrderedModule>>,
    parts: Vec<Arc<ModulePart>>,
}

impl SharingWalk {
    /// Verifies and orders `modules` for `options`' target, as `modules_generate` does before it.
    pub fn new(modules: Vec<Arc<Module>>, options: &CodegenOptions) -> Result<Self, CodegenError> {
        let mut walk = Self { modules: Vec::new(), parts: Vec::new() };
        for module in modules {
            let ordered = Arc::new(OrderedModule::of_module(module, &options.target.triple)?);
            walk.parts.extend(module_split(ordered.clone(), walk.modules.len() as u32));
            walk.modules.push(ordered);
        }
        Ok(walk)
    }

    /// Walks the program under `options` and counts the copies its LLVM modules take.
    pub fn copies(&self, executor: &dyn Executor, options: &CodegenOptions) -> Result<usize, PanicRecord> {
        let shared = parts_share(executor, self.modules.clone(), &self.parts, SharingRule::from_options(options))?;
        Ok(shared.iter().map(|part| part.copies.len()).sum())
    }
}

#[cfg(test)]
mod tests {
    use harness::jobs::ThreadExecutor;

    use super::*;
    use crate::ir::opcode::TrapKind;
    use crate::ir::{Class, FunctionBuilder, Symbols, Type};

    /// A module of the functions `names`, each of a constant, `additions` sums and its return.
    fn module_with(names: &[&str], additions: usize) -> Arc<OrderedModule> {
        let u32_type = Type::class(Class::U32);
        let mut symbols = Symbols::default();
        let mut functions = Vec::new();
        for name in names {
            let symbol = symbols.add(SymbolKind::Function, name.as_bytes());
            let mut builder = FunctionBuilder::new(symbol, &[u32_type], u32_type);
            let one = builder.integer(Class::U32, 1);
            let mut sum = builder.parameter(0);
            for _ in 0..additions {
                sum = builder.binary(Opcode::AddWrap, u32_type, sum, one);
            }
            builder.return_value(Some(sum));
            functions.push(builder.finish());
        }
        let module = Module { name: "unit".to_owned(), symbols, functions, entry: None };
        let triple = CodegenOptions::host().target.triple;
        Arc::new(OrderedModule::of_module(Arc::new(module), &triple).expect("the module verifies"))
    }

    #[test]
    fn std_functions_under_64_instructions_are_copied_in_every_mode_and_others_in_release_alone() {
        let additions = STD_COPIED_INSTRUCTIONS_MAX as usize - 2;
        let copied =
            |name: &str, additions: usize, max: Option<u32>| is_copied(&module_with(&[name], additions), 0, max);
        for name in ["std.io.f", "language.core.f"] {
            assert!(copied(name, additions, None) && !copied(name, additions + 1, None));
        }
        assert!(!copied("main.f", 0, None) && copied("main.f", 30, Some(32)) && !copied("main.f", 31, Some(32)));
    }

    #[test]
    fn a_trap_adds_nothing_to_a_functions_size() {
        let mut symbols = Symbols::default();
        let mut builder = FunctionBuilder::new(symbols.add(SymbolKind::Function, b"main.f"), &[], Type::VOID);
        builder.trap(TrapKind::Overflow, None);
        assert!(is_small(&builder.finish(), 0));
    }

    #[test]
    fn names_find_every_definition_of_every_module_and_no_other_name() {
        let first: Vec<String> = (0..200).map(|index| format!("first.f{index}")).collect();
        let first: Vec<&str> = first.iter().map(String::as_str).collect();
        let modules = [module_with(&first, 0), module_with(&["second.f"], 0)];
        let names = names_collect(&ThreadExecutor::new(1), &modules, SharingRule::from_options(&CodegenOptions::dev()))
            .expect("no job panics");
        for (module, ordered) in (0..).zip(&modules) {
            for function in 0..ordered.module.functions.len() as u32 {
                let found = names.find(ordered.module.function_name(function));
                assert_eq!(found, Some(FunctionPlace { module, function }));
            }
        }
        assert_eq!(names.find(b"second.g"), None);
    }
}
