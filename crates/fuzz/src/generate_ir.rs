//! nya IR built without the frontend, for the backend's tests, its bench and the `codegen` fuzz target: hello as week
//! 4's lowering gives it, and a seeded generator of valid IR over the opcode table's rows, each value's type tracked so
//! every operand fits its row and `module_verify` accepts every module: `module_random` writes one block per function,
//! `module_random_blocks` adds branches, switches, loops, slots, checks, calls through function values, variadic C
//! calls, the rows of vectors, floats and conversions, atomics, yields, cleanup scopes and tail calls.

use std::ops::Range;
use std::sync::Arc;

use backend::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use backend::ir::{
    Class, FunctionBuilder, IrFunction, Label, Module, SymbolIndex, SymbolKind, Symbols, Type, VECTOR_LANES, Value,
};
use harness::sim::Random;

const PARAMETERS_MAX: u64 = 4;
const STEPS_MAX: u64 = 40;
/// The regions one level of a function with blocks holds at most, how deep they nest, and a loop's iterations.
const REGIONS_MAX: u64 = 4;
const REGION_DEPTH_MAX: u32 = 3;
const CASES_MAX: u64 = 9;
const TRIPS_MAX: u64 = 4;
/// The rows one region of numbers holds at most.
const NUMBERS_MAX: u64 = 8;

/// `String`'s layout, R-107: `start: *u8` at 0 and `count: u64` at 8.
pub fn string_layout(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(16, 8, &[(0, Type::class(Class::Pointer)), (8, Type::class(Class::U64))])
}

/// A string literal's value: its `String` constant, the start a relocation to the text.
pub fn string_constant(builder: &mut FunctionBuilder, layout: Type, text: SymbolIndex, count: u64) -> Value {
    let mut bytes = [0u8; 16];
    bytes[8..].copy_from_slice(&count.to_le_bytes());
    builder.constant(layout, &bytes, &[(0, text)])
}

/// Hello as week 4's lowering gives it: `main` calls `io.println("hello, world")`, which writes the text and a
/// newline to descriptor 1 through `write`.
pub fn hello_module() -> Module {
    let mut symbols = Symbols::default();
    let main = symbols.add(SymbolKind::Function, b"hello.main");
    let println = symbols.add(SymbolKind::Function, b"io.println");
    let write = symbols.add(SymbolKind::CFunction, b"write");
    let text = symbols.add(SymbolKind::Text, b"hello, world");
    let newline = symbols.add(SymbolKind::Text, b"\n");

    let mut builder = FunctionBuilder::new(println, &[Type::layout(0)], Type::VOID);
    let layout = string_layout(&mut builder);
    let line = builder.parameter(0);
    let start_place = builder.field(layout, line, 0);
    let start = builder.load(Type::class(Class::Pointer), start_place);
    let count_place = builder.field(layout, line, 1);
    let count = builder.load(Type::class(Class::U64), count_place);
    let descriptor = builder.integer(Class::S32, 1);
    let write_address = builder.address(write);
    builder.call_c(write_address, Type::class(Class::S64), &[descriptor, start, count]);
    let newline_start = builder.address(newline);
    let one = builder.integer(Class::U64, 1);
    builder.call_c(write_address, Type::class(Class::S64), &[descriptor, newline_start, one]);
    builder.return_value(None);
    let println_function = builder.finish();

    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let layout = string_layout(&mut builder);
    let literal = string_constant(&mut builder, layout, text, 12);
    builder.call(println, Type::VOID, &[literal]);
    builder.return_value(None);
    let main_function = builder.finish();

    Module { name: "hello".to_owned(), symbols, functions: vec![main_function, println_function], entry: Some(0) }
}

/// The aggregates a generated function passes and reads: `String`, the tuple an `_overflow` row gives, and a union of a
/// tag, a payload and a variant without one, whose part is `void`, in functions with blocks alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Aggregate {
    String,
    Overflow(Class),
    Union(Class),
}

/// What a parameter, an argument or a result is, so a caller passes what its callee takes: the layout of an aggregate
/// is the function's own, and agrees with the callee's by its contents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    Scalar(Class),
    Aggregate(Aggregate),
}

/// The generator's state over one module.
struct Generator<'random> {
    random: &'random mut Random,
    symbols: Symbols,
    /// The functions generated so far, each callee's parameters and result.
    defined: Vec<(SymbolIndex, Vec<Shape>, Option<Shape>)>,
    /// The aggregate each layout of the function being generated holds, by layout index.
    layouts: Vec<Aggregate>,
    write: SymbolIndex,
    /// A variadic C function, `int printf(const char *, ...)`.
    print: SymbolIndex,
    text: SymbolIndex,
    external_count: u32,
    /// Whether functions hold the rows of more than one block.
    with_blocks: bool,
}

/// A value and its type, as the generator tracks it.
type Typed = (Value, Type);

impl Generator<'_> {
    fn below(&mut self, bound: u64) -> u64 {
        self.random.below(bound)
    }

    fn integer_class(&mut self) -> Class {
        Class::INTEGERS[self.below(Class::INTEGERS.len() as u64) as usize]
    }

    fn scalar_class(&mut self) -> Class {
        if self.below(6) == 0 { Class::Pointer } else { self.integer_class() }
    }

    fn shape(&mut self) -> Shape {
        if self.with_blocks && self.below(4) == 0 {
            let class = self.integer_class();
            return Shape::Aggregate(Aggregate::Union(class));
        }
        match self.below(8) {
            0 => Shape::Aggregate(Aggregate::String),
            1 => {
                let class = self.integer_class();
                Shape::Aggregate(Aggregate::Overflow(class))
            }
            _ => Shape::Scalar(self.scalar_class()),
        }
    }

    /// The function's layout of `aggregate`, added the first time it is asked for.
    fn layout_of(&mut self, builder: &mut FunctionBuilder, aggregate: Aggregate) -> Type {
        if let Some(index) = self.layouts.iter().position(|layout| *layout == aggregate) {
            return Type::layout(index as u32);
        }
        self.layouts.push(aggregate);
        match aggregate {
            Aggregate::String => string_layout(builder),
            Aggregate::Overflow(class) => {
                let bytes = u64::from(class.bytes());
                builder.layout_add(
                    bytes * 2,
                    class.bytes(),
                    &[(0, Type::class(class)), (bytes, Type::class(Class::B1))],
                )
            }
            Aggregate::Union(class) => {
                let bytes = u64::from(class.bytes());
                let parts = [(0, Type::class(Class::U8)), (bytes, Type::VOID), (bytes, Type::class(class))];
                builder.layout_add(bytes * 2, class.bytes(), &parts)
            }
        }
    }

    /// The function's type of a shape, `void` for none.
    fn type_of(&mut self, builder: &mut FunctionBuilder, shape: Option<Shape>) -> Type {
        match shape {
            None => Type::VOID,
            Some(Shape::Scalar(class)) => Type::class(class),
            Some(Shape::Aggregate(aggregate)) => self.layout_of(builder, aggregate),
        }
    }

    /// A new value of `aggregate`: a string literal, an `_overflow` row over two values of its class, or a union built
    /// in a slot and loaded.
    fn aggregate_make(&mut self, builder: &mut FunctionBuilder, pool: &[Typed], aggregate: Aggregate) -> Typed {
        let layout = self.layout_of(builder, aggregate);
        let value = match aggregate {
            Aggregate::String => {
                let count = self.below(64);
                string_constant(builder, layout, self.text, count)
            }
            Aggregate::Overflow(class) => {
                let opcode =
                    [Opcode::AddOverflow, Opcode::SubtractOverflow, Opcode::MultiplyOverflow][self.below(3) as usize];
                let (left, right) = (self.value_of(builder, pool, class), self.value_of(builder, pool, class));
                builder.binary(opcode, layout, left, right)
            }
            Aggregate::Union(class) => {
                let slot = builder.local(layout);
                let (tag_type, payload_type) = (Type::class(Class::U8), Type::class(class));
                let (tag, payload) = (self.value_of(builder, pool, Class::U8), self.value_of(builder, pool, class));
                let tag_place = builder.field(layout, slot, 0);
                builder.store(tag_type, tag_place, tag);
                let payload_place = builder.field(layout, slot, 2);
                builder.store(payload_type, payload_place, payload);
                builder.load(layout, slot)
            }
        };
        (value, layout)
    }

    /// A value of `shape`: one the function already has, or a new one.
    fn argument_of(&mut self, builder: &mut FunctionBuilder, pool: &[Typed], shape: Shape) -> Value {
        match shape {
            Shape::Scalar(class) => self.value_of(builder, pool, class),
            Shape::Aggregate(aggregate) => {
                let layout = self.layout_of(builder, aggregate);
                let candidates: Vec<Value> =
                    pool.iter().filter(|(_, value_type)| *value_type == layout).map(|(value, _)| *value).collect();
                if !candidates.is_empty() && self.below(4) != 0 {
                    return candidates[self.below(candidates.len() as u64) as usize];
                }
                self.aggregate_make(builder, pool, aggregate).0
            }
        }
    }

    /// The fields of `aggregate`, each its index and class.
    fn aggregate_fields(aggregate: Aggregate) -> [(u32, Class); 2] {
        match aggregate {
            Aggregate::String => [(0, Class::Pointer), (1, Class::U64)],
            Aggregate::Overflow(class) => [(0, class), (1, Class::B1)],
            Aggregate::Union(class) => [(0, Class::U8), (2, class)],
        }
    }

    /// A field of an aggregate value or of a `ptr`, loaded; or a load straight from either place.
    fn place_read(&mut self, builder: &mut FunctionBuilder, pool: &[Typed]) -> Typed {
        let aggregates: Vec<(Value, Aggregate)> = pool
            .iter()
            .filter_map(|(value, value_type)| {
                let index = value_type.as_layout()?;
                Some((*value, *self.layouts.get(index as usize)?))
            })
            .collect();
        let (place, aggregate) = if !aggregates.is_empty() && self.below(2) == 0 {
            aggregates[self.below(aggregates.len() as u64) as usize]
        } else {
            let aggregate = if self.below(2) == 0 {
                Aggregate::String
            } else {
                let class = self.integer_class();
                Aggregate::Overflow(class)
            };
            (self.value_of(builder, pool, Class::Pointer), aggregate)
        };
        let (index, class) = Self::aggregate_fields(aggregate)[self.below(2) as usize];
        let place = match self.below(3) {
            0 if index == 0 => place,
            _ => {
                let layout = self.layout_of(builder, aggregate);
                builder.field(layout, place, index)
            }
        };
        (builder.load(Type::class(class), place), Type::class(class))
    }

    fn constant_of(&mut self, builder: &mut FunctionBuilder, class: Class) -> Value {
        match class {
            Class::Pointer if self.below(4) == 0 => builder.constant(Type::class(Class::Pointer), &[0; 8], &[]),
            Class::Pointer => builder.address(self.text),
            Class::B1 | Class::B8 => {
                let bit = self.below(2);
                builder.integer(class, u128::from(bit))
            }
            _ => {
                let value = u128::from(self.random.next_u64()) | (u128::from(self.random.next_u64()) << 64);
                let value = match self.below(4) {
                    0 => 0,
                    1 => 1,
                    _ => value,
                };
                builder.integer(class, value)
            }
        }
    }

    /// A value of `class`: one the function already has, or a new constant.
    fn value_of(&mut self, builder: &mut FunctionBuilder, pool: &[Typed], class: Class) -> Value {
        let candidates: Vec<Value> =
            pool.iter().filter(|(_, value_type)| *value_type == Type::class(class)).map(|(value, _)| *value).collect();
        if !candidates.is_empty() && self.below(4) != 0 {
            return candidates[self.below(candidates.len() as u64) as usize];
        }
        self.constant_of(builder, class)
    }

    fn function(&mut self, module_name: &str, index: usize) -> IrFunction {
        let symbol = self.symbols.add(SymbolKind::Function, format!("{module_name}.f{index}").as_bytes());
        let parameter_count = self.below(PARAMETERS_MAX + 1);
        let shapes: Vec<Shape> = (0..parameter_count).map(|_| self.shape()).collect();
        let result = match self.below(3) {
            0 => None,
            1 if self.with_blocks => Some(self.shape()),
            _ => Some(Shape::Scalar(self.scalar_class())),
        };
        // A signature names the function's layouts in their order of first use, added once the builder is.
        self.layouts.clear();
        let mut signature_layouts: Vec<Aggregate> = Vec::new();
        let mut type_of = |shape: Shape| match shape {
            Shape::Scalar(class) => Type::class(class),
            Shape::Aggregate(aggregate) => {
                let index = signature_layouts.iter().position(|layout| *layout == aggregate).unwrap_or_else(|| {
                    signature_layouts.push(aggregate);
                    signature_layouts.len() - 1
                });
                Type::layout(index as u32)
            }
        };
        let parameters: Vec<Type> = shapes.iter().map(|shape| type_of(*shape)).collect();
        let result_type = result.map_or(Type::VOID, &mut type_of);
        let mut builder = FunctionBuilder::new(symbol, &parameters, result_type);
        for aggregate in signature_layouts {
            self.layout_of(&mut builder, aggregate);
        }
        let mut pool: Vec<Typed> = parameters
            .iter()
            .enumerate()
            .map(|(position, parameter)| (builder.parameter(position as u32), *parameter))
            .collect();
        let steps = self.below(STEPS_MAX) + 1;
        for _ in 0..steps {
            if let Some(typed) = self.step(&mut builder, &pool) {
                pool.push(typed);
            }
        }
        if self.with_blocks {
            self.regions(&mut builder, &mut pool, 0);
            if self.below(5) == 0 {
                // Any value of each parameter's type, another parameter's and one of this frame among them.
                let mut passed = Vec::with_capacity(parameters.len());
                for parameter in &parameters {
                    let fitting: Vec<Value> =
                        pool.iter().filter(|(_, held)| held == parameter).map(|(value, _)| *value).collect();
                    passed.push(fitting[self.below(fitting.len() as u64) as usize]);
                }
                builder.tail_call(symbol, &passed);
                self.defined.push((symbol, shapes, result));
                return builder.finish();
            }
        }
        let returned = result.map(|shape| self.argument_of(&mut builder, &pool, shape));
        builder.return_value(returned);
        self.defined.push((symbol, shapes, result));
        builder.finish()
    }

    /// A few regions after each other, each adding to the pool the values that dominate what follows.
    fn regions(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>, depth: u32) {
        let nested = depth < REGION_DEPTH_MAX;
        for _ in 0..self.below(REGIONS_MAX) + 1 {
            builder.site_set(self.below(1 << 16) as u32);
            match self.below(if nested { 13 } else { 8 }) {
                0 => {
                    if let Some(typed) = self.step(builder, pool) {
                        pool.push(typed);
                    }
                }
                1 => self.slot_scalar(builder, pool),
                2 => self.slot_aggregate(builder, pool),
                3 => {
                    let condition = self.value_of(builder, pool, Class::B1);
                    let kind = TrapKind::ALL[self.below(TrapKind::ALL.len() as u64) as usize];
                    let message = (self.below(2) == 0).then_some(self.text);
                    builder.check(condition, kind, message);
                }
                4 => self.elements(builder, pool),
                5 => self.call_through_value(builder, pool),
                6 => self.numbers(builder, pool),
                7 => self.atomics(builder, pool),
                8 | 9 => self.choice(builder, pool, depth),
                10 => self.cases(builder, pool, depth),
                11 => self.deferred(builder, pool, depth),
                _ => self.counted_loop(builder, pool, depth),
            }
        }
    }

    fn pick<Item: Copy>(&mut self, items: &[Item]) -> Item {
        items[self.below(items.len() as u64) as usize]
    }

    /// A value of `lanes` lanes, scalar or vector: one of `values`, or a new constant, a float's of any bits.
    fn lanes_value(&mut self, builder: &mut FunctionBuilder, values: &[Typed], class: Class, lanes: u32) -> Value {
        let value_type = if lanes == 1 { Type::class(class) } else { Type::vector(class, lanes) };
        let candidates: Vec<Value> =
            values.iter().filter(|(_, candidate)| *candidate == value_type).map(|(value, _)| *value).collect();
        if !candidates.is_empty() && self.below(4) != 0 {
            return self.pick(&candidates);
        }
        let bits: Vec<u128> = (0..lanes)
            .map(|_| {
                let bits = u128::from(self.random.next_u64()) | (u128::from(self.random.next_u64()) << 64);
                if class.is_boolean() { bits & 1 } else { bits }
            })
            .collect();
        if lanes == 1 { builder.integer(class, bits[0]) } else { builder.vector(class, &bits) }
    }

    /// A few rows over scalars or vectors of one lane count, floats and conversions among them; what they compare,
    /// reduce or convert to an integer scalar joins the pool.
    fn numbers(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        const FLOATS: &[Class] = &[Class::F32, Class::F64];
        const FLOAT_BINARY: &[Opcode] =
            &[Opcode::FloatAdd, Opcode::FloatSubtract, Opcode::FloatMultiply, Opcode::FloatDivide];
        const INTEGER_BINARY: &[Opcode] = &[
            Opcode::Add,
            Opcode::Multiply,
            Opcode::SubtractWrap,
            Opcode::Divide,
            Opcode::Remainder,
            Opcode::DivideWrap,
            Opcode::RemainderWrap,
            Opcode::BitXor,
            Opcode::ShiftLeft,
            Opcode::ShiftRight,
        ];
        // Four lanes of the widest class are the widest vector.
        let counts: Vec<u32> =
            [1].into_iter().chain(VECTOR_LANES.iter().copied().filter(|lanes| *lanes <= 4)).collect();
        let lanes = self.pick(&counts);
        let typed = |class: Class| if lanes == 1 { Type::class(class) } else { Type::vector(class, lanes) };
        let mut values: Vec<Typed> = Vec::new();
        for _ in 0..self.below(NUMBERS_MAX) + 1 {
            let (float, integer) = (self.pick(FLOATS), self.integer_class());
            let made = match self.below(9) {
                0 => {
                    let (left, right) = (
                        self.lanes_value(builder, &values, float, lanes),
                        self.lanes_value(builder, &values, float, lanes),
                    );
                    let opcode = self.pick(FLOAT_BINARY);
                    (builder.binary(opcode, typed(float), left, right), typed(float))
                }
                1 => {
                    let [left, right, addend] =
                        std::array::from_fn(|_| self.lanes_value(builder, &values, float, lanes));
                    (builder.float_multiply_add(typed(float), left, right, addend), typed(float))
                }
                2 => {
                    let value = self.lanes_value(builder, &values, float, lanes);
                    (builder.unary(Opcode::FloatNegate, typed(float), value), typed(float))
                }
                3 => {
                    let opcode = self.pick(INTEGER_BINARY);
                    let (left, right) = (
                        self.lanes_value(builder, &values, integer, lanes),
                        self.lanes_value(builder, &values, integer, lanes),
                    );
                    (builder.binary(opcode, typed(integer), left, right), typed(integer))
                }
                4 => {
                    let class = if self.below(2) == 0 { float } else { integer };
                    let opcode =
                        self.pick(&[Opcode::Equal, Opcode::NotEqual, Opcode::CompareLess, Opcode::CompareGreaterEqual]);
                    let (left, right) = (
                        self.lanes_value(builder, &values, class, lanes),
                        self.lanes_value(builder, &values, class, lanes),
                    );
                    (builder.compare(opcode, left, right), typed(Class::B1))
                }
                5 => {
                    let opcode = self.pick(&[Opcode::Convert, Opcode::ConvertRound]);
                    let source = if self.below(2) == 0 { integer } else { self.pick(Class::FLOATS) };
                    let target = self.pick(Class::FLOATS);
                    let value = self.lanes_value(builder, &values, source, lanes);
                    (builder.unary(opcode, typed(target), value), typed(target))
                }
                6 => {
                    let opcode = self.pick(&[
                        Opcode::Convert,
                        Opcode::ConvertRound,
                        Opcode::ConvertTruncate,
                        Opcode::ConvertSaturate,
                    ]);
                    let source = self.pick(Class::FLOATS);
                    let value = self.lanes_value(builder, &values, source, lanes);
                    (builder.unary(opcode, typed(integer), value), typed(integer))
                }
                7 => {
                    let (from, to) = self.pick(&[
                        (Class::F16, Class::U16),
                        (Class::U32, Class::F32),
                        (Class::F64, Class::S64),
                        (Class::S128, Class::U128),
                    ]);
                    let value = self.lanes_value(builder, &values, from, lanes);
                    (builder.unary(Opcode::Bitcast, typed(to), value), typed(to))
                }
                _ => {
                    let class = self.pick(Class::ALL);
                    let class = if matches!(class, Class::Void | Class::Pointer) { integer } else { class };
                    let slot = builder.local(typed(class));
                    let value = self.lanes_value(builder, &values, class, lanes);
                    builder.store(typed(class), slot, value);
                    (builder.load(typed(class), slot), typed(class))
                }
            };
            values.push(made);
        }
        let scalar = Type::class(Class::B1);
        for (value, value_type) in values {
            match value_type.as_vector() {
                Some((Class::B1, _)) => {
                    let opcode = self.pick(&[Opcode::ReduceAnd, Opcode::ReduceOr]);
                    pool.push((builder.unary(opcode, scalar, value), scalar));
                }
                None if value_type.as_class().is_some_and(|class| !class.is_float()) => pool.push((value, value_type)),
                _ => {}
            }
        }
    }

    /// Atomics on a slot of their own, orderings and all, a fence, a yield and a `validated` load.
    fn atomics(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        // The widest atomic every target has without a lock is 64 bits.
        let classes: Vec<Class> = Class::INTEGERS.iter().copied().filter(|class| class.bits() <= 64).collect();
        let class = self.pick(&classes);
        let slot = builder.local(Type::class(class));
        let ordering = self.pick(MemoryOrdering::ALL);
        let loads = if ordering.orders_load() { ordering } else { MemoryOrdering::Acquire };
        let stores = if ordering.orders_store() { ordering } else { MemoryOrdering::Release };
        let (left, right) = (self.value_of(builder, pool, class), self.value_of(builder, pool, class));
        builder.atomic_store(class, slot, left, stores);
        let operation = self.pick(AtomicOperation::ALL);
        pool.push((builder.atomic_rmw(operation, class, slot, right, ordering), Type::class(class)));
        builder.fence(ordering);
        builder.yield_point(self.below(1 << 10) as u32);
        let tuple = self.layout_of(builder, Aggregate::Overflow(class));
        let opcode = self.pick(&[Opcode::CompareExchange, Opcode::CompareExchangeWeak]);
        pool.push((builder.compare_exchange(opcode, tuple, slot, [left, right], [ordering, loads]), tuple));
        pool.push((builder.atomic_load(class, slot, loads), Type::class(class)));
        let greatest = u128::from(self.below(100));
        pool.push((builder.load_validated(Type::class(class), slot, &[(0, greatest), (110, 120)]), Type::class(class)));
    }

    /// A cleanup scope whose body holds regions of its own and leaves by one or two cleanup edges, each to its own
    /// expansion of the deferred code.
    fn deferred(&mut self, builder: &mut FunctionBuilder, pool: &[Typed], depth: u32) {
        let (body, first, second, join) = (builder.label(), builder.label(), builder.label(), builder.label());
        let scope = builder.cleanup_scope_begin();
        builder.jump(body.block(), &[]);
        builder.label_begin(body, &[]);
        let mut inner = pool.to_vec();
        self.regions(builder, &mut inner, depth + 1);
        let condition = self.value_of(builder, &inner, Class::B1);
        builder.branch(condition, (first.block(), &[]), (second.block(), &[]));
        for expansion in [first, second] {
            builder.cleanup_begin(scope, expansion, &[]);
            let mut inner = pool.to_vec();
            self.regions(builder, &mut inner, depth + 1);
            builder.jump(join.block(), &[]);
        }
        builder.label_begin(join, &[]);
    }

    /// A slot of a scalar, written and read back.
    fn slot_scalar(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        let class = if self.below(5) == 0 { Class::B1 } else { self.scalar_class() };
        let slot = builder.local(Type::class(class));
        let value = self.value_of(builder, pool, class);
        builder.store(Type::class(class), slot, value);
        pool.push((builder.load(Type::class(class), slot), Type::class(class)));
        pool.push((slot, Type::class(Class::Pointer)));
    }

    /// A slot an aggregate is copied to, a field read back and the whole loaded.
    fn slot_aggregate(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        let class = self.integer_class();
        let aggregate =
            [Aggregate::String, Aggregate::Overflow(class), Aggregate::Union(class)][self.below(3) as usize];
        let value = self.argument_of(builder, pool, Shape::Aggregate(aggregate));
        let layout = self.layout_of(builder, aggregate);
        let slot = builder.local(layout);
        builder.copy(layout, slot, value);
        let (index, class) = Self::aggregate_fields(aggregate)[self.below(2) as usize];
        let place = builder.field(layout, slot, index);
        pool.push((builder.load(Type::class(class), place), Type::class(class)));
        pool.push((builder.load(layout, slot), layout));
    }

    /// The place some elements on from a pointer.
    fn elements(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        let element = if self.below(3) == 0 {
            self.layout_of(builder, Aggregate::String)
        } else {
            Type::class(self.scalar_class())
        };
        let (start, index) = (self.value_of(builder, pool, Class::Pointer), self.value_of(builder, pool, Class::U64));
        pool.push((builder.element(element, start, index), Type::class(Class::Pointer)));
    }

    /// A call through the address of a function of the module, or through any pointer.
    fn call_through_value(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>) {
        if self.defined.is_empty() || self.below(4) == 0 {
            let callee = self.value_of(builder, pool, Class::Pointer);
            let argument = self.value_of(builder, pool, Class::U64);
            builder.call_value(callee, callee, Type::VOID, &[argument]);
            return;
        }
        let pick = self.below(self.defined.len() as u64) as usize;
        let (symbol, parameters, result) = self.defined[pick].clone();
        let arguments: Vec<Value> =
            parameters.iter().map(|parameter| self.argument_of(builder, pool, *parameter)).collect();
        let callee = builder.address(symbol);
        let result = self.type_of(builder, result);
        let value = builder.call_value(callee, callee, result, &arguments);
        if !result.is_void() {
            pool.push((value, result));
        }
    }

    /// One arm of a choice: its regions, then a jump to `join` with a value of `class`, or a trap.
    fn arm(&mut self, builder: &mut FunctionBuilder, pool: &[Typed], depth: u32, join: Label, class: Class) {
        let mut inner = pool.to_vec();
        self.regions(builder, &mut inner, depth + 1);
        if self.below(6) == 0 {
            builder.trap(TrapKind::Tag, None);
        } else {
            let value = self.value_of(builder, &inner, class);
            builder.jump(join.block(), &[value]);
        }
    }

    /// A branch to two arms, or past one, whose values join in a block argument.
    fn choice(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>, depth: u32) {
        let class = self.scalar_class();
        let condition = self.value_of(builder, pool, Class::B1);
        let (then, otherwise, join) = (builder.label(), builder.label(), builder.label());
        let skipped = self.value_of(builder, pool, class);
        let past = self.below(3) == 0;
        if past {
            builder.branch(condition, (then.block(), &[]), (join.block(), &[skipped]));
        } else {
            builder.branch(condition, (then.block(), &[]), (otherwise.block(), &[]));
            builder.label_begin(otherwise, &[]);
            self.arm(builder, pool, depth, join, class);
        }
        builder.label_begin(then, &[]);
        self.arm(builder, pool, depth, join, class);
        builder.label_begin(join, &[Type::class(class)]);
        pool.push((builder.argument(0), Type::class(class)));
    }

    /// A switch whose cases enter arms or pass a value straight to the join, two of its edges often equal.
    fn cases(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>, depth: u32) {
        let class = self.scalar_class();
        let scrutinee_class = if self.below(5) == 0 { Class::B8 } else { self.integer_class() };
        let scrutinee = self.value_of(builder, pool, scrutinee_class);
        let bound = if scrutinee_class == Class::B8 { 2 } else { CASES_MAX };
        let first = self.below(8) as u128;
        let count = self.below(bound) + 1;
        let (arm, join) = (builder.label(), builder.label());
        let passed: Vec<[Value; 1]> = (0..count).map(|_| [self.value_of(builder, pool, class)]).collect();
        let default = [self.value_of(builder, pool, class)];
        let first = if scrutinee_class == Class::B8 { 0 } else { first };
        let cases: Vec<(u128, u32, &[Value])> = passed
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let straight = index > 0;
                let block = if straight { join.block() } else { arm.block() };
                (first + index as u128, block, if straight { value.as_slice() } else { &[] })
            })
            .rev()
            .collect();
        builder.switch(scrutinee, (join.block(), &default), &cases);
        builder.label_begin(arm, &[]);
        self.arm(builder, pool, depth, join, class);
        builder.label_begin(join, &[Type::class(class)]);
        pool.push((builder.argument(0), Type::class(class)));
    }

    /// A loop of a few iterations whose header takes the count and a carried value.
    fn counted_loop(&mut self, builder: &mut FunctionBuilder, pool: &mut Vec<Typed>, depth: u32) {
        let class = self.scalar_class();
        let count_type = Type::class(Class::U32);
        let (header, body, done) = (builder.label(), builder.label(), builder.label());
        let start = builder.integer(Class::U32, 0);
        let one = builder.integer(Class::U32, 1);
        let trips = u128::from(self.below(TRIPS_MAX));
        let trips = builder.integer(Class::U32, trips);
        let carried = self.value_of(builder, pool, class);
        builder.jump(header.block(), &[start, carried]);
        builder.label_begin(header, &[count_type, Type::class(class)]);
        let count = builder.argument(0);
        pool.push((builder.argument(1), Type::class(class)));
        let more = builder.compare(Opcode::CompareLess, count, trips);
        builder.branch(more, (body.block(), &[]), (done.block(), &[]));
        builder.label_begin(body, &[]);
        let mut inner = pool.clone();
        self.regions(builder, &mut inner, depth + 1);
        let next = builder.binary(Opcode::AddWrap, count_type, count, one);
        let carried = self.value_of(builder, &inner, class);
        builder.jump(header.block(), &[next, carried]);
        builder.label_begin(done, &[]);
    }

    /// One instruction, or a few that make one value; the value it adds to the pool.
    fn step(&mut self, builder: &mut FunctionBuilder, pool: &[Typed]) -> Option<Typed> {
        const BINARY: &[Opcode] = &[
            Opcode::Add,
            Opcode::Subtract,
            Opcode::Multiply,
            Opcode::AddWrap,
            Opcode::SubtractWrap,
            Opcode::MultiplyWrap,
            Opcode::Divide,
            Opcode::Remainder,
            Opcode::BitAnd,
            Opcode::BitOr,
            Opcode::BitXor,
        ];
        const COMPARES: &[Opcode] = &[
            Opcode::Equal,
            Opcode::NotEqual,
            Opcode::CompareLess,
            Opcode::CompareLessEqual,
            Opcode::CompareGreater,
            Opcode::CompareGreaterEqual,
        ];
        match self.below(13) {
            0 => {
                let class = self.scalar_class();
                Some((self.constant_of(builder, class), Type::class(class)))
            }
            1 | 2 => {
                let opcode = BINARY[self.below(BINARY.len() as u64) as usize];
                let class = if opcode.is_bitwise() && self.below(3) == 0 { Class::B1 } else { self.integer_class() };
                let (left, right) = (self.value_of(builder, pool, class), self.value_of(builder, pool, class));
                Some((builder.binary(opcode, Type::class(class), left, right), Type::class(class)))
            }
            3 => {
                let class = self.integer_class();
                let opcode = if self.below(2) == 0 { Opcode::ShiftLeft } else { Opcode::ShiftRight };
                let value = self.value_of(builder, pool, class);
                let count_class = self.integer_class();
                let count = self.value_of(builder, pool, count_class);
                Some((builder.binary(opcode, Type::class(class), value, count), Type::class(class)))
            }
            4 => {
                let class = if self.below(3) == 0 { Class::B1 } else { self.integer_class() };
                let value = self.value_of(builder, pool, class);
                Some((builder.unary(Opcode::BitNot, Type::class(class), value), Type::class(class)))
            }
            5 => {
                let class = self.scalar_class();
                let opcode = if class == Class::Pointer {
                    COMPARES[self.below(2) as usize]
                } else {
                    COMPARES[self.below(COMPARES.len() as u64) as usize]
                };
                let (left, right) = (self.value_of(builder, pool, class), self.value_of(builder, pool, class));
                Some((builder.compare(opcode, left, right), Type::class(Class::B1)))
            }
            6 => {
                let bit_patterns: Vec<Typed> = pool
                    .iter()
                    .copied()
                    .filter(|(_, value_type)| value_type.as_class().is_some_and(Class::is_bit_pattern))
                    .collect();
                let source = match bit_patterns.len() {
                    0 => {
                        let class = self.integer_class();
                        (self.constant_of(builder, class), Type::class(class))
                    }
                    count => bit_patterns[self.below(count as u64) as usize],
                };
                let source_class = source.1.as_class().unwrap_or(Class::U8);
                let wrap = source_class.is_integer() && source_class.bits() > 8 && self.below(2) == 0;
                if wrap {
                    let narrower: Vec<Class> =
                        Class::INTEGERS.iter().copied().filter(|class| class.bits() < source_class.bits()).collect();
                    let target = narrower[self.below(narrower.len() as u64) as usize];
                    return Some((
                        builder.unary(Opcode::ConvertWrap, Type::class(target), source.0),
                        Type::class(target),
                    ));
                }
                let target = if self.below(5) == 0 { Class::B8 } else { self.integer_class() };
                Some((builder.unary(Opcode::Convert, Type::class(target), source.0), Type::class(target)))
            }
            7 => {
                let class = self.integer_class();
                Some(self.aggregate_make(builder, pool, Aggregate::Overflow(class)))
            }
            8 => Some(self.aggregate_make(builder, pool, Aggregate::String)),
            10 | 11 => Some(self.place_read(builder, pool)),
            9 if self.with_blocks && self.below(2) == 0 => Some(self.call_variadic(builder, pool)),
            9 => {
                let descriptor = self.value_of(builder, pool, Class::S32);
                let start = self.value_of(builder, pool, Class::Pointer);
                let count = self.value_of(builder, pool, Class::U64);
                let write = builder.address(self.write);
                Some((
                    builder.call_c(write, Type::class(Class::S64), &[descriptor, start, count]),
                    Type::class(Class::S64),
                ))
            }
            _ => self.call(builder, pool),
        }
    }

    /// A call of `printf` with up to three arguments past its own parameter, of classes C does not promote.
    fn call_variadic(&mut self, builder: &mut FunctionBuilder, pool: &[Typed]) -> Typed {
        const PASSED: &[Class] = &[Class::S32, Class::U32, Class::S64, Class::U64, Class::Pointer];
        let mut arguments = vec![self.value_of(builder, pool, Class::Pointer)];
        for _ in 0..self.below(4) {
            let class = self.pick(PASSED);
            arguments.push(self.value_of(builder, pool, class));
        }
        let print = builder.address(self.print);
        let printed = Type::class(Class::S32);
        (builder.call_c_variadic(print, printed, 1, &arguments), printed)
    }

    /// A call of an earlier function of the module, or of a function another module defines.
    fn call(&mut self, builder: &mut FunctionBuilder, pool: &[Typed]) -> Option<Typed> {
        let (callee, parameters, result) = if !self.defined.is_empty() && self.below(2) == 0 {
            let pick = self.below(self.defined.len() as u64) as usize;
            self.defined[pick].clone()
        } else {
            let symbol =
                self.symbols.add(SymbolKind::Function, format!("elsewhere.g{}", self.external_count).as_bytes());
            self.external_count += 1;
            let count = self.below(PARAMETERS_MAX + 1);
            let parameters = (0..count).map(|_| self.shape()).collect();
            let result = match self.below(2) {
                0 => None,
                _ if self.with_blocks => Some(self.shape()),
                _ => Some(Shape::Scalar(self.scalar_class())),
            };
            (symbol, parameters, result)
        };
        let arguments: Vec<Value> =
            parameters.iter().map(|parameter| self.argument_of(builder, pool, *parameter)).collect();
        let result = self.type_of(builder, result);
        let value = builder.call(callee, result, &arguments);
        (!result.is_void()).then_some((value, result))
    }
}

/// A seeded module named `name` of `function_count` functions, each calling earlier ones and functions of other
/// modules; it holds no entry.
pub fn module_random(random: &mut Random, name: &str, function_count: u64) -> Module {
    module_generate(random, name, function_count, false)
}

/// `module_random` with functions of many blocks: branches, switches, loops and cleanup scopes nested, block arguments,
/// slots, copies, aggregates loaded and returned, elements, checks with sites, calls through function values,
/// variadic C calls, tail calls, vectors, floats and atomics.
pub fn module_random_blocks(random: &mut Random, name: &str, function_count: u64) -> Module {
    module_generate(random, name, function_count, true)
}

/// The module's functions in two files, whose halves name each other's functions where they did in one.
pub fn module_halves(module: &Module) -> [Arc<Module>; 2] {
    let count = module.functions.len();
    [module_range(module, "first", 0..count / 2), module_range(module, "second", count / 2..count)]
}

/// A file of the module's functions in `range`, named after the module and `suffix`.
fn module_range(module: &Module, suffix: &str, range: Range<usize>) -> Arc<Module> {
    let entry = module.entry.filter(|entry| range.contains(&(*entry as usize)));
    Arc::new(Module {
        name: format!("{}_{suffix}", module.name),
        symbols: module.symbols.clone(),
        entry: entry.map(|entry| entry - range.start as u32),
        functions: module.functions[range].to_vec(),
    })
}

fn module_generate(random: &mut Random, name: &str, function_count: u64, with_blocks: bool) -> Module {
    let mut symbols = Symbols::default();
    let write = symbols.add(SymbolKind::CFunction, b"write");
    let print = symbols.add(SymbolKind::CFunction, b"printf");
    let text = symbols.add(SymbolKind::Text, "generated text, \u{e9}t\u{e9}\n".as_bytes());
    let mut generator = Generator {
        random,
        symbols,
        defined: Vec::new(),
        layouts: Vec::new(),
        write,
        print,
        text,
        external_count: 0,
        with_blocks,
    };
    let functions = (0..function_count as usize).map(|index| generator.function(name, index)).collect();
    Module { name: name.to_owned(), symbols: generator.symbols, functions, entry: None }
}
