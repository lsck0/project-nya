//! The bytes the IR hash reads name one function, R-017: a decoder written from the opcode table alone reads them back
//! into it, over every row, generated functions and verified mutants of both, and two functions have equal streams
//! exactly when they have equal dumps, R-378.

use std::collections::BTreeMap;

use backend::ir::opcode::Opcode;
use backend::ir::{
    Block, Class, FIELD_WORDS, Field, FunctionBuilder, Instruction, IrFunction, Layout, Lifetime, Module,
    POINTER_BYTES_MARK, SITE_NONE, SymbolIndex, SymbolKind, Symbols, TrapSite, Type, Value, module_verify,
};
use fuzz::generate_ir::{hello_module, module_random_blocks};
use harness::sim::{Random, Seed};

use crate::codegen_llvm::{generate_one, opcode_module};

/// Reads a stream back, the operands of each opcode by its row in `ir/opcode.rs`.
struct Decoder<'stream> {
    bytes: &'stream [u8],
    symbols: Symbols,
    function: IrFunction,
}

impl Decoder<'_> {
    fn take<const COUNT: usize>(&mut self) -> [u8; COUNT] {
        let (taken, rest) = self.bytes.split_first_chunk().expect("the stream goes on");
        self.bytes = rest;
        *taken
    }

    fn word(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }

    fn long(&mut self) -> [u32; 2] {
        [self.word(), self.word()]
    }

    fn bytes(&mut self, count: usize) -> Vec<u8> {
        let (taken, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        taken.to_vec()
    }

    fn symbol(&mut self) -> u32 {
        let kinds = [SymbolKind::Function, SymbolKind::CFunction, SymbolKind::Text];
        let kind = self.word();
        let kind = kinds.into_iter().find(|known| *known as u32 == kind).expect("a symbol's kind");
        let count = self.word() as usize;
        let bytes = self.bytes(count);
        self.symbols.add(kind, &bytes).0
    }

    /// An instruction's index or `none` as it is, a block argument from its block and position.
    fn value(&mut self) -> u32 {
        let word = self.word();
        if word == Value::NONE.0 || word & Value::ARGUMENT == 0 {
            return word;
        }
        let block = self.function.blocks[(word & !Value::ARGUMENT) as usize];
        Value::argument(block.arguments_start + self.word()).0
    }

    fn values(&mut self) -> Vec<u32> {
        let count = self.word();
        (0..count).map(|_| self.value()).collect()
    }

    /// Writes a record to `extra`; its index.
    fn record(&mut self, words: &[u32]) -> u32 {
        self.function.extra.extend(words);
        (self.function.extra.len() - words.len()) as u32
    }

    fn list(&mut self) -> u32 {
        let values = self.values();
        let index = self.record(&[values.len() as u32]);
        self.record(&values);
        index
    }

    /// An edge's value, for a `switch`'s case, its block and its list.
    fn edge(&mut self) -> (Option<[u32; 4]>, [u32; 2]) {
        let value = (self.word() == 1).then(|| std::array::from_fn(|_| self.word()));
        let block = self.word();
        (value, [block, self.list()])
    }

    fn constant(&mut self) -> u32 {
        let byte_count = self.word();
        let bytes = self.bytes(byte_count as usize);
        let count = self.word();
        let relocations: Vec<[u32; 2]> = (0..count).map(|_| [self.word(), self.symbol()]).collect();
        let index = self.record(&[byte_count, count]);
        for chunk in bytes.chunks(4) {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            self.record(&[u32::from_le_bytes(word)]);
        }
        self.record(relocations.as_flattened());
        index
    }

    fn operands(&mut self, opcode: Opcode) -> [u32; 2] {
        const NONE: u32 = Value::NONE.0;
        match opcode.name() {
            "const" => [self.constant(), NONE],
            "local" | "context" => [NONE; 2],
            "bit_not" | "reduce_and" | "reduce_or" | "float_negate" | "convert" | "convert_wrap" | "convert_round"
            | "convert_truncate" | "convert_saturate" | "bitcast" | "return" => [self.value(), NONE],
            "field" => [self.value(), self.word()],
            "load" => {
                let place = self.value();
                let count = self.word();
                let words: Vec<u32> = (0..count * 8).map(|_| self.word()).collect();
                if count == 0 {
                    return [place, NONE];
                }
                let index = self.record(&[count]);
                self.record(&words);
                [place, index]
            }
            "fence" | "yield" => [self.word(), NONE],
            "atomic_load" => [self.value(), self.word()],
            "atomic_store" => {
                let (place, record) = (self.value(), [self.value(), self.word()]);
                [place, self.record(&record)]
            }
            "atomic_rmw" => {
                let (place, record) = (self.value(), [self.word(), self.value(), self.word()]);
                [place, self.record(&record)]
            }
            "compare_exchange" | "compare_exchange_weak" => {
                let (place, record) = (self.value(), [self.value(), self.value(), self.word(), self.word()]);
                [place, self.record(&record)]
            }
            "float_multiply_add" => {
                let (first, record) = (self.value(), [self.value(), self.value()]);
                [first, self.record(&record)]
            }
            "call" | "tail_call" => [self.symbol(), self.list()],
            "call_value" | "call_c" => [self.value(), self.list()],
            "call_c_variadic" => {
                let (callee, fixed) = (self.value(), self.word());
                let index = self.record(&[fixed]);
                self.list();
                [callee, index]
            }
            "check" | "trap" => {
                let condition = if opcode == Opcode::Check { self.value() } else { NONE };
                let kind = self.word();
                let message = if self.word() == 1 { self.symbol() } else { NONE };
                [condition, self.record(&[kind, message])]
            }
            "jump" => self.edge().1,
            "branch" => {
                let condition = self.value();
                let edges = [self.edge().1, self.edge().1];
                [condition, self.record(edges.as_flattened())]
            }
            "switch" => {
                let scrutinee = self.value();
                let mut cases = Vec::new();
                let default = loop {
                    match self.edge() {
                        (Some(value), [block, list]) => cases.extend(value.into_iter().chain([block, list])),
                        (None, edge) => break edge,
                    }
                };
                let index = self.record(&[cases.len() as u32 / 6, default[0], default[1]]);
                self.record(&cases);
                [scrutinee, index]
            }
            _ => [self.value(), self.value()],
        }
    }

    fn function(mut self) -> (Symbols, IrFunction) {
        let mut layout_count = self.word();
        if layout_count & POINTER_BYTES_MARK != 0 {
            self.function.pointer_bytes = u8::try_from(layout_count & !POINTER_BYTES_MARK).expect("a size");
            layout_count = self.word();
        }
        for _ in 0..layout_count {
            let [low, high] = self.long();
            let (align, field_count, is_union) = (self.word(), self.word(), self.word() == 1);
            let fields: Vec<[u32; 4]> =
                (0..field_count).map(|_| [self.word(), self.word(), self.word(), self.word()]).collect();
            let fields_start = self.record(fields.as_flattened());
            let size = u64::from(low) | u64::from(high) << 32;
            self.function.layouts.push(Layout { size, align, fields_start, field_count, is_union });
        }
        self.function.symbol = SymbolIndex(self.symbol());
        self.function.result = Type(self.word());
        self.function.c_symbol = (self.word() == 1).then(|| SymbolIndex(self.symbol()));
        self.function.takes_environment = self.word() == 1;
        self.function.cleanup_scopes = (0..self.word()).map(|_| self.word()).collect();
        let lifetimes: Vec<Lifetime> =
            (0..self.word()).map(|_| Lifetime { instruction: self.word(), end: self.word() }).collect();
        self.function.lifetimes_set(&lifetimes);
        let mut instructions_start = 0;
        for _ in 0..self.word() {
            let argument_count = self.word();
            let arguments: Vec<u32> = (0..argument_count).map(|_| self.word()).collect();
            let arguments_start = self.record(&arguments);
            let [cleanup_scope, cleanup_of, instruction_count] = [self.word(), self.word(), self.word()];
            self.function.blocks.push(Block {
                arguments_start,
                argument_count,
                instructions_start,
                instruction_count,
                cleanup_scope,
                cleanup_of,
            });
            instructions_start += instruction_count;
        }
        for instruction in 0..self.word() {
            let opcode = Opcode::ALL[self.word() as usize];
            let type_word = Type(self.word());
            let operands = self.operands(opcode);
            self.function.instructions.push(Instruction { opcode, type_word, operands });
            let offset = self.word();
            if offset != SITE_NONE {
                self.function.sites.push(TrapSite { instruction, offset, line: 0, column: 0 });
            }
        }
        assert!(self.bytes.is_empty(), "the stream ends with the function");
        (self.symbols, self.function)
    }
}

/// `function` alone in a module of its own symbols.
fn module_of(symbols: &Symbols, function: &IrFunction) -> Module {
    Module { name: "unit".to_owned(), symbols: symbols.clone(), functions: vec![function.clone()], entry: None }
}

fn decoded(stream: &[u8]) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"none");
    let mut function = FunctionBuilder::new(symbol, &[], Type::VOID).finish();
    function.blocks.clear();
    function.extra.clear();
    let (symbols, function) = Decoder { bytes: stream, symbols: Symbols::default(), function }.function();
    module_of(&symbols, &function)
}

fn dump(module: &Module) -> String {
    module.items().iter().map(|item| item.line() + "\n").collect()
}

/// The streams and dumps seen, each naming the other.
#[derive(Default)]
struct Seen {
    dump_of: BTreeMap<Vec<u8>, String>,
    stream_of: BTreeMap<String, Vec<u8>>,
}

impl Seen {
    /// Reads the module's one function back from its stream and compares the two by verifier, stream, dump and, where
    /// `with_code`, the LLVM IR of each.
    fn check(&mut self, module: &Module, with_code: bool) {
        let stream = module.functions[0].stream(&module.symbols);
        let text = dump(module);
        let known = self.dump_of.insert(stream.clone(), text.clone());
        assert!(known.is_none_or(|known| known == text), "one stream, two dumps, of\n{text}");
        let known = self.stream_of.insert(text.clone(), stream.clone());
        assert!(known.is_none_or(|known| known == stream), "one dump, two streams:\n{text}");

        let read = decoded(&stream);
        assert_eq!(module_verify(&read), Ok(()), "{text}");
        assert!(read.functions[0].stream(&read.symbols) == stream, "the function read back has the stream of\n{text}");
        assert_eq!(dump(&read), text);
        let code = |module: Module| generate_one(module).map(|object| object.text).map_err(|error| error.to_string());
        if with_code {
            assert_eq!(code(read), code(module.clone()), "{text}");
        }
    }
}

/// One word of the function changed to another it holds or a near one; whether the function still verifies is open.
fn mutate(function: &mut IrFunction, random: &mut Random) {
    let mut pick = |count: usize| random.below(count.max(1) as u64) as usize;
    let near = [0, 1, 2, 3, u32::MAX, u32::MAX - 1];
    let mut words: Vec<u32> = function.extra.clone();
    words.extend(function.instructions.iter().flat_map(|instruction| instruction.operands));
    let other = words.get(pick(words.len())).copied().unwrap_or(0);
    let step = near[pick(near.len())];
    let kind = pick(8);
    let change = |word: &mut u32| *word = if kind % 2 == 0 { word.wrapping_add(step) } else { other };
    match pick(11) {
        0..=2 => {
            let index = pick(function.extra.len());
            function.extra.get_mut(index).into_iter().for_each(change);
        }
        3 | 4 => {
            let index = pick(function.instructions.len());
            change(&mut function.instructions[index].operands[kind / 4]);
        }
        5 => {
            let (index, from) = (pick(function.instructions.len()), pick(function.instructions.len()));
            function.instructions[index].type_word = function.instructions[from].type_word;
        }
        6 => {
            let (index, opcode) = (pick(function.instructions.len()), pick(Opcode::ALL.len()));
            function.instructions[index].opcode = Opcode::ALL[opcode];
        }
        7 => {
            let index = pick(function.blocks.len());
            let block = &mut function.blocks[index];
            change([&mut block.cleanup_scope, &mut block.cleanup_of, &mut block.argument_count][kind % 3]);
        }
        8 => {
            let index = pick(function.layouts.len());
            function.layouts.get_mut(index).into_iter().for_each(|layout| layout.is_union ^= true);
        }
        9 => {
            // A field's own alignment, the last of its words.
            let layouts = function.layouts.iter().filter(|layout| layout.field_count > 0);
            let words: Vec<u32> = layouts
                .flat_map(|layout| (1..=layout.field_count).map(|field| layout.fields_start + field * FIELD_WORDS - 1))
                .collect();
            let align = 1 << (kind / 2);
            words.get(pick(words.len())).into_iter().for_each(|word| function.extra[*word as usize] = align);
        }
        _ => {
            let index = pick(function.sites.len());
            function.sites.get_mut(index).into_iter().for_each(|site| change(&mut site.offset));
        }
    }
}

/// A function C calls, over what a layout says for C alone: a union of one field in a struct whose field is aligned by
/// itself.
fn c_marks_module() -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.marks");
    let layout = Type::layout(1);
    let mut builder = FunctionBuilder::new(symbol, &[layout], layout);
    let field = |field_type, align| Field { offset: 0, field_type, align };
    let union = builder.layout_add_c(8, 8, true, &[field(Type::class(Class::F64), 0)]);
    builder.layout_add_c(16, 16, false, &[field(union, 16)]);
    builder.c_symbol_set(symbols.add(SymbolKind::CFunction, b"marks"));
    builder.return_value(Some(builder.parameter(0)));
    module_of(&symbols, &builder.finish())
}

#[test]
fn a_stream_reads_back_into_its_one_function() {
    const SEEDS: u64 = 48;
    const MUTANTS: usize = 40;
    const MUTANTS_PER_CODE: usize = 16;
    let mut modules: Vec<Module> = Opcode::landed().map(opcode_module).collect();
    modules.push(hello_module());
    modules.push(c_marks_module());
    modules.extend((0..SEEDS).map(|seed| module_random_blocks(&mut Random::from_seed(Seed(seed)), "generated", 3)));
    let mut random = Random::from_seed(Seed(17));
    let mut seen = Seen::default();
    let mut mutants = 0;
    for module in &modules {
        for function in &module.functions {
            let mut original = module_of(&module.symbols, function);
            let function = &mut original.functions[0];
            let checked = (0..).zip(&function.instructions).filter(|(_, instruction)| instruction.has_site());
            function.sites = checked
                .map(|(instruction, _)| TrapSite { instruction, offset: instruction * 3, line: 0, column: 0 })
                .collect();
            assert_eq!(module_verify(&original), Ok(()));
            seen.check(&original, true);
            for _ in 0..MUTANTS {
                let mut mutant = original.clone();
                mutate(&mut mutant.functions[0], &mut random);
                if !mutant.functions[0].instructions.iter().any(|instruction| instruction.opcode.phase().is_some())
                    && module_verify(&mutant).is_ok()
                {
                    seen.check(&mutant, mutants % MUTANTS_PER_CODE == 0);
                    mutants += 1;
                }
            }
        }
    }
    assert!(mutants > 200 && seen.dump_of.len() > 300, "{mutants} mutants verified, {} streams", seen.dump_of.len());
}

/// An unused layout moves the words of `extra` after it, so an operand that names a block argument by its index there
/// names another argument.
#[test]
fn an_unused_layout_changes_no_operand() {
    let word = Type::class(Class::U32);
    let build = |padded: bool, returns_first: bool| {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[word, word], word);
        if padded {
            builder.layout_add(4, 4, &[(0, word)]);
        }
        builder.jump(1, &[builder.parameter(0)]);
        builder.block_begin(&[word]);
        let first = builder.argument(0);
        builder.jump(2, &[builder.parameter(1)]);
        builder.block_begin(&[word]);
        let second = builder.argument(0);
        builder.return_value(Some(if returns_first { first } else { second }));
        module_of(&symbols, &builder.finish())
    };
    let stream = |padded, returns_first| {
        let module = build(padded, returns_first);
        assert_eq!(module_verify(&module), Ok(()));
        module.functions[0].stream(&module.symbols)
    };
    assert_ne!(stream(false, false), stream(true, true));
    assert_eq!(stream(false, false), stream(true, false), "a layout no type reaches is no part of the function");
}

#[test]
fn a_stream_and_a_dump_say_a_pointers_size_where_it_is_another() {
    let pointer = Type::class(Class::Pointer);
    let module_with = |pointer_bytes: u32| {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        builder.pointer_bytes_set(pointer_bytes);
        builder.local(pointer);
        builder.return_value(None);
        module_of(&symbols, &builder.finish())
    };
    let [narrow, wide] = [4, 8].map(module_with);
    let stream = |module: &Module| module.functions[0].stream(&module.symbols);
    assert!(dump(&narrow).contains("ptr: size 4\n"), "{}", dump(&narrow));
    assert!(!dump(&wide).contains("ptr: size"), "{}", dump(&wide));
    assert_ne!(stream(&narrow), stream(&wide));
    for module in [narrow, wide] {
        let read = decoded(&stream(&module));
        assert_eq!(module_verify(&read), Ok(()));
        assert_eq!(read.pointer_bytes(), module.pointer_bytes());
        assert_eq!(dump(&read), dump(&module));
    }
}
