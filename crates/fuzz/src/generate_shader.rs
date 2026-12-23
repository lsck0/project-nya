//! Shaders built as nya IR without the frontend: the two of `examples/image/image.nl`, and a seeded generator of
//! compute entries whose regions nest, are left early at any depth and call helpers.

use std::sync::Arc;

use backend::codegen_spirv::{
    BLOCK_NONE, Binding, Builtin, Mark, Parameter, Region, RegionKind, Shader, Stage, StructName, Texture,
};
use backend::ir::opcode::{Opcode, TrapKind};
use backend::ir::{Class, FunctionBuilder, IrFunction, Label, Module, SymbolIndex, SymbolKind, Symbols, Type, Value};
use harness::sim::Random;

pub const F32: Type = Type::class(Class::F32);
pub const U32: Type = Type::class(Class::U32);
pub const S32: Type = Type::class(Class::S32);
pub const F32X2: Type = Type::vector(Class::F32, 2);
pub const F32X4: Type = Type::vector(Class::F32, 4);
pub const U32X3: Type = Type::vector(Class::U32, 3);

/// `Slice(*T)` as a shader's function sees it: the pointer, and the count as a `u32`, R-091.
pub fn slice_layout(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(16, 8, &[(0, Type::class(Class::Pointer)), (8, U32)])
}

/// `gpu.Texture2D(f32x4)` on the CPU: its texels, width and height.
pub fn texture_layout(builder: &mut FunctionBuilder) -> Type {
    let pointer = Type::class(Class::Pointer);
    builder.layout_add(24, 8, &[(0, pointer), (8, U32), (16, U32), (20, U32)])
}

pub fn float(builder: &mut FunctionBuilder, value: f32) -> Value {
    builder.integer(Class::F32, u128::from(value.to_bits()))
}

/// Lane `lane` of a vector, read through a slot as the lowering reads it.
pub fn lane_read(builder: &mut FunctionBuilder, vector: Type, value: Value, lane: u32) -> Value {
    let class = vector.lane().expect("a vector has lanes");
    let slot = builder.local(vector);
    builder.store(vector, slot, value);
    let index = builder.integer(Class::U64, u128::from(lane));
    let place = builder.element(Type::class(class), slot, index);
    builder.load(Type::class(class), place)
}

/// The vector of `lanes`, written through a slot as the lowering writes it.
pub fn lanes_join(builder: &mut FunctionBuilder, class: Class, lanes: &[Value]) -> Value {
    let vector = Type::vector(class, lanes.len() as u32);
    let slot = builder.local(vector);
    for (index, lane) in lanes.iter().enumerate() {
        let index = builder.integer(Class::U64, index as u128);
        let place = builder.element(Type::class(class), slot, index);
        builder.store(Type::class(class), place, *lane);
    }
    builder.load(vector, slot)
}

/// The place `slice[index]` of a slice of `layout`; the caller has checked the index.
pub fn slice_element(builder: &mut FunctionBuilder, layout: Type, element: Type, slice: Value, index: Value) -> Value {
    let start = builder.field(layout, slice, 0);
    let start = builder.load(Type::class(Class::Pointer), start);
    let index = builder.unary(Opcode::Convert, Type::class(Class::U64), index);
    builder.element(element, start, index)
}

fn parameter(name: &str, binding: Binding) -> Parameter {
    Parameter { name: name.to_owned(), binding }
}

fn struct_name(value_type: Type, name: &str, fields: &[&str]) -> StructName {
    let fields = fields.iter().map(|field| (*field).to_owned()).collect();
    StructName { function: 0, value_type, name: name.to_owned(), fields }
}

fn varying_layout(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(32, 16, &[(0, F32X4), (16, F32X2)])
}

/// `picture_vertex` of `examples/image/image.nl`: a corner of the clip volume, its texture coordinate beside it.
pub fn image_vertex() -> Shader {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"image.picture_vertex");
    let (corner, varying) = (Type::layout(0), Type::layout(1));
    let mut builder = FunctionBuilder::new(symbol, &[corner], varying);
    builder.layout_add(8, 8, &[(0, F32X2)]);
    varying_layout(&mut builder);
    let position = builder.field(corner, builder.parameter(0), 0);
    let position = builder.load(F32X2, position);
    let (x, y) = (lane_read(&mut builder, F32X2, position, 0), lane_read(&mut builder, F32X2, position, 1));
    let (zero, half, one) = (float(&mut builder, 0.0), float(&mut builder, 0.5), float(&mut builder, 1.0));
    let result = builder.local(varying);
    let whole = lanes_join(&mut builder, Class::F32, &[x, y, zero, one]);
    let place = builder.field(varying, result, 0);
    builder.store(F32X4, place, whole);
    let half_x = builder.binary(Opcode::FloatMultiply, F32, half, x);
    let half_y = builder.binary(Opcode::FloatMultiply, F32, half, y);
    let across = builder.binary(Opcode::FloatAdd, F32, half, half_x);
    let down = builder.binary(Opcode::FloatSubtract, F32, half, half_y);
    let uv = lanes_join(&mut builder, Class::F32, &[across, down]);
    let place = builder.field(varying, result, 1);
    builder.store(F32X2, place, uv);
    let result = builder.load(varying, result);
    builder.return_value(Some(result));
    let functions = vec![builder.finish()];
    Shader {
        module: Arc::new(Module { name: "image_vertex".to_owned(), symbols, functions, entry: None }),
        entry: 0,
        name: "picture_vertex".to_owned(),
        stage: Stage::Vertex,
        workgroup: [0; 3],
        parameters: vec![parameter("corner", Binding::Input(vec![Mark::Location]))],
        result: vec![Mark::Position, Mark::Location],
        names: vec![struct_name(corner, "Corner", &["position"]), struct_name(varying, "Varying", &["position", "uv"])],
        builtins: Vec::new(),
        regions: vec![Vec::new()],
        is_wide: false,
        has_lines: true,
    }
}

/// `picture_fragment` of `examples/image/image.nl`: the picture's colour, opaque.
pub fn image_fragment() -> Shader {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"image.picture_fragment");
    let sample = symbols.add(SymbolKind::Function, b"gpu.Texture2D.sample");
    let (varying, texture, shaded) = (Type::layout(0), Type::layout(1), Type::layout(2));
    let mut builder = FunctionBuilder::new(symbol, &[varying, texture], shaded);
    varying_layout(&mut builder);
    texture_layout(&mut builder);
    builder.layout_add(16, 16, &[(0, F32X4)]);
    let uv = builder.field(varying, builder.parameter(0), 1);
    let uv = builder.load(F32X2, uv);
    let picture = builder.parameter(1);
    let texel = builder.call(sample, F32X4, &[picture, uv]);
    let mut lanes: Vec<Value> = (0..3).map(|lane| lane_read(&mut builder, F32X4, texel, lane)).collect();
    lanes.push(float(&mut builder, 1.0));
    let color = lanes_join(&mut builder, Class::F32, &lanes);
    let result = builder.local(shaded);
    let place = builder.field(shaded, result, 0);
    builder.store(F32X4, place, color);
    let result = builder.load(shaded, result);
    builder.return_value(Some(result));
    let functions = vec![builder.finish()];
    let picture = Texture { class: Class::F32, lanes: 4, is_volume: false };
    Shader {
        module: Arc::new(Module { name: "image_fragment".to_owned(), symbols, functions, entry: None }),
        entry: 0,
        name: "picture_fragment".to_owned(),
        stage: Stage::Fragment,
        workgroup: [0; 3],
        parameters: vec![
            parameter("input", Binding::Input(vec![Mark::Position, Mark::Location])),
            parameter("picture", Binding::Sampler { slot: 0, texture: picture }),
        ],
        result: vec![Mark::Target(0)],
        names: vec![struct_name(varying, "Varying", &["position", "uv"]), struct_name(shaded, "Shaded", &["color"])],
        builtins: vec![(sample, Builtin::Sample)],
        regions: vec![Vec::new()],
        is_wide: false,
        has_lines: true,
    }
}

// ----------------------------------------------------------------------------------------------- generated shaders

/// The slots every generated function computes in, which its result is mixed from.
const SLOTS: usize = 4;
const REGIONS_MAX: u64 = 4;
const HELPERS_MAX: u64 = 3;
/// How deep the regions of a function nest, for the readers, and where a driver compiles the shader, every call inlined.
pub const DEPTH_MAX: u32 = 4;
pub const DEPTH_DRIVEN: u32 = 2;
/// The invocations one group of a generated entry has.
pub const GENERATED_WORKGROUP: u32 = 8;

/// What a statement can leave early: a region's merge, and for a loop its next iteration.
#[derive(Clone, Copy)]
struct Around {
    merge: Label,
    again: Option<Label>,
}

struct Generator<'random> {
    random: &'random mut Random,
    builder: FunctionBuilder,
    regions: Vec<Region>,
    slots: Vec<Value>,
    around: Vec<Around>,
    /// The slice the entry and its helpers read, and the helpers there are.
    input: Value,
    helpers: Vec<SymbolIndex>,
    result: Type,
    /// Whether rows that trap on some operands stand in the shader.
    traps: bool,
    depth_max: u32,
}

impl Generator<'_> {
    fn below(&mut self, bound: u64) -> u64 {
        self.random.below(bound)
    }

    fn slot(&mut self) -> Value {
        let index = self.below(SLOTS as u64) as usize;
        self.slots[index]
    }

    fn number(&mut self) -> Value {
        if self.below(4) == 0 {
            let value = if self.below(2) == 0 { self.below(16) } else { u64::from(self.random.next_u64() as u32) };
            return self.builder.integer(Class::U32, u128::from(value));
        }
        let slot = self.slot();
        self.builder.load(U32, slot)
    }

    fn condition(&mut self) -> Value {
        let mask = self.below(7) + 1;
        let (value, mask) = (self.number(), self.builder.integer(Class::U32, u128::from(mask)));
        let bits = self.builder.binary(Opcode::BitAnd, U32, value, mask);
        let other = u128::from(self.below(4));
        let other = self.builder.integer(Class::U32, other);
        let opcode = [Opcode::Equal, Opcode::NotEqual, Opcode::CompareLess, Opcode::CompareGreaterEqual];
        let opcode = opcode[self.below(4) as usize];
        self.builder.compare(opcode, bits, other)
    }

    /// One computation, its result mixed into a slot.
    fn step(&mut self) {
        let kinds = if self.traps { 9 } else { 7 };
        let (left, right) = (self.number(), self.number());
        let computed = match self.below(kinds) {
            0 | 1 => {
                let opcodes = [
                    Opcode::AddWrap,
                    Opcode::SubtractWrap,
                    Opcode::MultiplyWrap,
                    Opcode::BitAnd,
                    Opcode::BitOr,
                    Opcode::BitXor,
                ];
                let opcode = opcodes[self.below(6) as usize];
                self.builder.binary(opcode, U32, left, right)
            }
            2 => self.shift(left, right),
            3 => self.divide(left, right),
            4 => self.floats(left, right),
            5 => self.narrow(left, right),
            6 => {
                if self.helpers.is_empty() {
                    self.input_read(left)
                } else {
                    let index = self.below(self.helpers.len() as u64) as usize;
                    let helper = self.helpers[index];
                    let input = self.input;
                    self.builder.call(helper, U32, &[left, right, input])
                }
            }
            7 => {
                let opcodes = [
                    Opcode::Add,
                    Opcode::Subtract,
                    Opcode::Multiply,
                    Opcode::Divide,
                    Opcode::Remainder,
                    Opcode::ShiftLeft,
                ];
                let opcode = opcodes[self.below(6) as usize];
                let class = if self.below(2) == 0 { Class::U32 } else { Class::S32 };
                let value_type = Type::class(class);
                let left = self.builder.unary(Opcode::Bitcast, value_type, left);
                let right = self.builder.unary(Opcode::Bitcast, value_type, right);
                let result = self.builder.binary(opcode, value_type, left, right);
                self.builder.unary(Opcode::Bitcast, U32, result)
            }
            _ => {
                let fits = self.builder.compare(Opcode::CompareLessEqual, left, right);
                self.builder.check(fits, TrapKind::Assert, None);
                right
            }
        };
        let slot = self.slot();
        let held = self.builder.load(U32, slot);
        let mixed = self.builder.binary(Opcode::BitXor, U32, held, computed);
        self.builder.store(U32, slot, mixed);
    }

    fn shift(&mut self, left: Value, right: Value) -> Value {
        let mask = self.builder.integer(Class::U32, 31);
        let count = if self.below(2) == 0 { self.builder.binary(Opcode::BitAnd, U32, right, mask) } else { mask };
        let class = if self.below(2) == 0 { Class::U32 } else { Class::S32 };
        let left = self.builder.unary(Opcode::Bitcast, Type::class(class), left);
        let opcode = if self.below(2) == 0 { Opcode::ShiftLeft } else { Opcode::ShiftRight };
        let shifted = self.builder.binary(opcode, Type::class(class), left, count);
        self.builder.unary(Opcode::Bitcast, U32, shifted)
    }

    /// By a constant, or wrapping by any value.
    fn divide(&mut self, left: Value, right: Value) -> Value {
        let is_wrapped = self.below(2) == 0;
        let opcodes =
            if is_wrapped { [Opcode::DivideWrap, Opcode::RemainderWrap] } else { [Opcode::Divide, Opcode::Remainder] };
        let opcode = opcodes[self.below(2) as usize];
        let class = if self.below(2) == 0 { Class::U32 } else { Class::S32 };
        let divisor = if is_wrapped && self.below(2) == 0 {
            self.builder.unary(Opcode::Bitcast, Type::class(class), right)
        } else {
            let divisor = u128::from(self.below(30) + u64::from(!is_wrapped));
            self.builder.integer(class, divisor)
        };
        let left = self.builder.unary(Opcode::Bitcast, Type::class(class), left);
        let result = self.builder.binary(opcode, Type::class(class), left, divisor);
        self.builder.unary(Opcode::Bitcast, U32, result)
    }

    /// Small whole floats through a vector, exact on every device, back to an integer.
    fn floats(&mut self, left: Value, right: Value) -> Value {
        let mask = self.builder.integer(Class::U32, 0xff);
        let small = [left, right].map(|value| {
            let value = self.builder.binary(Opcode::BitAnd, U32, value, mask);
            self.builder.unary(Opcode::ConvertRound, F32, value)
        });
        let first = lanes_join(&mut self.builder, Class::F32, &small);
        let second = lanes_join(&mut self.builder, Class::F32, &[small[1], small[0]]);
        let opcodes = [Opcode::FloatAdd, Opcode::FloatSubtract, Opcode::FloatMultiply];
        let opcode = opcodes[self.below(3) as usize];
        let sum = self.builder.binary(opcode, F32X2, first, second);
        let lane = self.below(2) as u32;
        let lane = lane_read(&mut self.builder, F32X2, sum, lane);
        let whole = self.builder.unary(Opcode::ConvertSaturate, S32, lane);
        self.builder.unary(Opcode::Bitcast, U32, whole)
    }

    fn narrow(&mut self, left: Value, right: Value) -> Value {
        let class = [Class::U8, Class::S8, Class::U16, Class::S16][self.below(4) as usize];
        let value_type = Type::class(class);
        let left = self.builder.unary(Opcode::ConvertWrap, value_type, left);
        let right = self.builder.unary(Opcode::ConvertWrap, value_type, right);
        let opcode =
            [Opcode::AddWrap, Opcode::MultiplyWrap, Opcode::SubtractWrap, Opcode::BitXor][self.below(4) as usize];
        let result = self.builder.binary(opcode, value_type, left, right);
        let is_less = self.builder.compare(Opcode::CompareLess, result, right);
        let bit = self.builder.unary(Opcode::Convert, U32, is_less);
        let widened = self.builder.unary(Opcode::Convert, S32, result);
        let widened = self.builder.unary(Opcode::Bitcast, U32, widened);
        self.builder.binary(Opcode::AddWrap, U32, widened, bit)
    }

    /// `input[value & 7]`, whose bound the entry's caller holds.
    fn input_read(&mut self, value: Value) -> Value {
        let mask = self.builder.integer(Class::U32, u128::from(GENERATED_WORKGROUP - 1));
        let index = self.builder.binary(Opcode::BitAnd, U32, value, mask);
        let input = self.input;
        let place = slice_element(&mut self.builder, Type::layout(0), U32, input, index);
        self.builder.load(U32, place)
    }

    fn region_open(&mut self, kind: RegionKind, start: u32) -> usize {
        self.regions.push(Region { kind, start, end: 0, merge: BLOCK_NONE, again: BLOCK_NONE });
        self.regions.len() - 1
    }

    /// The index the next block gets, the one being written having ended.
    fn region_close(&mut self, region: usize, merge: Label) {
        let end = self.builder.label_begin(merge, &[]);
        self.regions[region].end = end;
        self.regions[region].merge = end;
    }

    /// The block being written ends by leaving some region around, or by returning, sometimes.
    fn leave(&mut self) -> bool {
        if self.below(5) == 0 && self.result == U32 {
            let value = self.number();
            self.builder.return_value(Some(value));
            return true;
        }
        if self.around.is_empty() {
            return false;
        }
        let index = self.below(self.around.len() as u64) as usize;
        let around = self.around[index];
        let label = around.again.filter(|_| self.below(2) == 0).unwrap_or(around.merge);
        self.builder.jump(label.block(), &[]);
        true
    }

    /// Statements; `true` when the last one ended the block.
    fn statements(&mut self, depth: u32) -> bool {
        for _ in 0..self.below(REGIONS_MAX) + 1 {
            self.step();
            if depth >= self.depth_max {
                continue;
            }
            match self.below(6) {
                0 => self.choice(depth),
                1 => self.cases(depth),
                2 => self.counted_loop(depth),
                3 => self.block(depth),
                4 => {
                    // `if condition { leave }`, the shape a guard and a `?` have.
                    let condition = self.condition();
                    let start = self.builder.block_index();
                    let region = self.region_open(RegionKind::If, start);
                    let (then, merge) = (self.builder.label(), self.builder.label());
                    self.builder.branch(condition, (then.block(), &[]), (merge.block(), &[]));
                    self.builder.label_begin(then, &[]);
                    if !self.leave() {
                        self.builder.jump(merge.block(), &[]);
                    }
                    self.region_close(region, merge);
                }
                _ => {}
            }
        }
        false
    }

    fn arm(&mut self, depth: u32, merge: Label) {
        self.statements(depth + 1);
        if self.below(3) != 0 || !self.leave() {
            self.builder.jump(merge.block(), &[]);
        }
    }

    fn choice(&mut self, depth: u32) {
        let condition = self.condition();
        let start = self.builder.block_index();
        let region = self.region_open(RegionKind::If, start);
        let (then, otherwise, merge) = (self.builder.label(), self.builder.label(), self.builder.label());
        self.builder.branch(condition, (then.block(), &[]), (otherwise.block(), &[]));
        for arm in [then, otherwise] {
            self.builder.label_begin(arm, &[]);
            self.arm(depth, merge);
        }
        self.region_close(region, merge);
    }

    fn cases(&mut self, depth: u32) {
        let mask = self.builder.integer(Class::U32, 3);
        let value = self.number();
        let value = self.builder.binary(Opcode::BitAnd, U32, value, mask);
        let start = self.builder.block_index();
        let region = self.region_open(RegionKind::Switch, start);
        let labels: Vec<Label> = (0..self.below(3) + 1).map(|_| self.builder.label()).collect();
        let merge = self.builder.label();
        let default = if self.below(2) == 0 { merge } else { labels[0] };
        let first = usize::from(default.block() == labels[0].block());
        let cases: Vec<(u128, u32, &[Value])> = labels[first..]
            .iter()
            .enumerate()
            .map(|(index, label)| (index as u128, label.block(), [].as_slice()))
            .collect();
        self.builder.switch(value, (default.block(), &[]), &cases);
        for label in labels {
            self.builder.label_begin(label, &[]);
            self.arm(depth, merge);
        }
        self.region_close(region, merge);
    }

    /// A loop of a few iterations counted in a slot of its own, so any `continue` still counts.
    fn counted_loop(&mut self, depth: u32) {
        let trips = u128::from(self.below(4) + 1);
        let (left, zero, one) =
            (self.builder.local(U32), self.builder.integer(Class::U32, 0), self.builder.integer(Class::U32, 1));
        let trips = self.builder.integer(Class::U32, trips);
        self.builder.store(U32, left, trips);
        let (body, again, merge) = (self.builder.label(), self.builder.label(), self.builder.label());
        self.builder.jump(body.block(), &[]);
        let start = self.builder.label_begin(body, &[]);
        let region = self.region_open(RegionKind::Loop, start);
        let count = self.builder.load(U32, left);
        let is_done = self.builder.compare(Opcode::Equal, count, zero);
        let guard = self.region_open(RegionKind::If, start);
        let (stop, rest) = (self.builder.label(), self.builder.label());
        self.builder.branch(is_done, (stop.block(), &[]), (rest.block(), &[]));
        self.builder.label_begin(stop, &[]);
        self.builder.jump(merge.block(), &[]);
        self.region_close(guard, rest);
        self.around.push(Around { merge, again: Some(again) });
        self.statements(depth + 1);
        self.around.pop();
        self.builder.jump(again.block(), &[]);
        self.regions[region].again = self.builder.label_begin(again, &[]);
        let count = self.builder.load(U32, left);
        let count = self.builder.binary(Opcode::SubtractWrap, U32, count, one);
        self.builder.store(U32, left, count);
        self.builder.jump(body.block(), &[]);
        self.region_close(region, merge);
    }

    fn block(&mut self, depth: u32) {
        let (body, merge) = (self.builder.label(), self.builder.label());
        self.builder.jump(body.block(), &[]);
        let start = self.builder.label_begin(body, &[]);
        let region = self.region_open(RegionKind::Block, start);
        self.around.push(Around { merge, again: None });
        self.arm(depth, merge);
        self.around.pop();
        self.region_close(region, merge);
    }

    /// Fills the slots, runs the statements and mixes the slots into one number.
    fn body(&mut self, seeds: &[Value]) -> Value {
        for index in 0..SLOTS {
            let slot = self.builder.local(U32);
            let salt = self.builder.integer(Class::U32, (index as u128 * 0x9e37_79b9) & 0xffff_ffff);
            let seed = self.builder.binary(Opcode::AddWrap, U32, seeds[index % seeds.len()], salt);
            self.builder.store(U32, slot, seed);
            self.slots.push(slot);
        }
        self.statements(0);
        let mut mixed = self.builder.integer(Class::U32, 0x811c_9dc5);
        let prime = self.builder.integer(Class::U32, 0x0100_0193);
        for slot in self.slots.clone() {
            let value = self.builder.load(U32, slot);
            mixed = self.builder.binary(Opcode::BitXor, U32, mixed, value);
            mixed = self.builder.binary(Opcode::MultiplyWrap, U32, mixed, prime);
        }
        mixed
    }
}

/// The words a generated shader reads, one for each invocation.
pub type Words = [u32; GENERATED_WORKGROUP as usize];

/// The shader's module with a `main` that runs its generated entry for each invocation in turn and writes the output's
/// bytes to descriptor 1: the CPU's half of R-095's comparison.
pub fn shader_main(shader: &Shader, input: &Words) -> Module {
    let mut module = Module::clone(&shader.module);
    let entry = module.functions[shader.entry as usize].symbol;
    let main = module.symbols.add(SymbolKind::Function, b"shader.main");
    let write = module.symbols.add(SymbolKind::CFunction, b"write");
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let slice = slice_layout(&mut builder);
    let fields: Vec<(u64, Type)> = (0..u64::from(GENERATED_WORKGROUP)).map(|index| (4 * index, U32)).collect();
    let words = builder.layout_add(4 * fields.len() as u64, 4, &fields);
    let bytes: Vec<u8> = input.iter().flat_map(|word| word.to_le_bytes()).collect();
    let read = builder.constant(words, &bytes, &[]);
    let written = builder.local(words);
    let zeros = builder.constant(words, &vec![0; bytes.len()], &[]);
    builder.instruction_push(Opcode::Copy, words, [written.0, zeros.0]);
    let count = builder.integer(Class::U32, u128::from(GENERATED_WORKGROUP));
    let slices = [read, written].map(|array| {
        let start = builder.field(words, array, 0);
        let whole = builder.local(slice);
        let place = builder.field(slice, whole, 0);
        builder.store(Type::class(Class::Pointer), place, start);
        let place = builder.field(slice, whole, 1);
        builder.store(U32, place, count);
        builder.load(slice, whole)
    });
    for lane in 0..GENERATED_WORKGROUP {
        let invocation = builder.vector(Class::U32, &[u128::from(lane), 0, 0]);
        builder.call(entry, Type::VOID, &[invocation, slices[0], slices[1]]);
    }
    let write = builder.address(write);
    let (descriptor, size) = (builder.integer(Class::S32, 1), builder.integer(Class::U64, bytes.len() as u128));
    let start = builder.field(words, written, 0);
    builder.call_c(write, Type::class(Class::S64), &[descriptor, start, size]);
    builder.return_value(None);
    module.functions.push(builder.finish());
    module.entry = Some(module.functions.len() as u32 - 1);
    module
}

/// A seeded compute entry `generated(invocation: u32x3, input: Slice(*u32), output: Slice(*mut u32))` that writes one
/// number for each invocation; `input` and `output` hold `GENERATED_WORKGROUP` elements. Without `traps` no row of it
/// can trap, so its CPU run and its GPU run write the same.
pub fn shader_random(random: &mut Random, name: &str, traps: bool, depth_max: u32) -> Shader {
    let mut symbols = Symbols::default();
    let entry = symbols.add(SymbolKind::Function, format!("{name}.generated").as_bytes());
    let mut functions: Vec<IrFunction> = Vec::new();
    let mut regions: Vec<Vec<Region>> = Vec::new();
    let mut helpers = Vec::new();
    for index in 0..random.below(HELPERS_MAX + 1) {
        let symbol = symbols.add(SymbolKind::Function, format!("{name}.helper{index}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, &[U32, U32, Type::layout(0)], U32);
        slice_layout(&mut builder);
        let input = builder.parameter(2);
        let seeds = [builder.parameter(0), builder.parameter(1)];
        let mut generator = Generator {
            random: &mut *random,
            builder,
            regions: Vec::new(),
            slots: Vec::new(),
            around: Vec::new(),
            input,
            helpers: helpers.clone(),
            result: U32,
            traps,
            depth_max,
        };
        let result = generator.body(&seeds);
        generator.builder.return_value(Some(result));
        functions.push(generator.builder.finish());
        regions.push(generator.regions);
        helpers.push(symbol);
    }
    let mut builder = FunctionBuilder::new(entry, &[U32X3, Type::layout(0), Type::layout(0)], Type::VOID);
    slice_layout(&mut builder);
    let (invocation, input, output) = (builder.parameter(0), builder.parameter(1), builder.parameter(2));
    let lane = lane_read(&mut builder, U32X3, invocation, 0);
    let mut generator = Generator {
        random,
        builder,
        regions: Vec::new(),
        slots: Vec::new(),
        around: Vec::new(),
        input,
        helpers,
        result: Type::VOID,
        traps,
        depth_max,
    };
    let own = generator.input_read(lane);
    let result = generator.body(&[lane, own]);
    let place = slice_element(&mut generator.builder, Type::layout(0), U32, output, lane);
    generator.builder.store(U32, place, result);
    generator.builder.return_value(None);
    functions.push(generator.builder.finish());
    regions.push(generator.regions);
    Shader {
        entry: functions.len() as u32 - 1,
        module: Arc::new(Module { name: name.to_owned(), symbols, functions, entry: None }),
        name: "generated".to_owned(),
        stage: Stage::Compute,
        workgroup: [GENERATED_WORKGROUP, 1, 1],
        parameters: vec![
            parameter("invocation", Binding::Invocation),
            parameter("input", Binding::Storage { slot: 0, element: U32, is_written: false }),
            parameter("output", Binding::Storage { slot: 0, element: U32, is_written: true }),
        ],
        result: Vec::new(),
        names: Vec::new(),
        builtins: Vec::new(),
        regions,
        is_wide: false,
        has_lines: true,
    }
}

/// The WGSL naga gives for a SPIR-V module, or what it says is wrong with it.
pub fn naga_accepts(module: &[u8]) -> Result<String, String> {
    use naga::back::wgsl::{WriterFlags, write_string};
    use naga::valid::{Capabilities, ValidationFlags, Validator};
    let module = naga::front::spv::parse_u8_slice(module, &naga::front::spv::Options::default())
        .map_err(|error| format!("naga reads: {error:?}"))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|error| format!("naga validates: {error:?}"))?;
    write_string(&module, &info, WriterFlags::empty()).map_err(|error| format!("naga writes: {error:?}"))
}
