//! `crates/backend/src/codegen_spirv/words.rs`: the layouts of structs in buffers, R-092, held against the CPU's.

use backend::codegen_spirv::{Binding, Form, Shader, Stage, shader_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, Field, FunctionBuilder, Module, SymbolKind, Symbols, Type, Value};
use harness::sim::Platform;

use fuzz::generate_shader::{F32, F32X2, F32X4, S32, U32, lane_read, lanes_join, slice_element, slice_layout};

use super::body::{Draft, POINTER, bytes_write, compute_run, readers_take, refusal, runner, words_bytes, written};

/// A struct as `@gpu.layout` packs it: its size, and each field's offset and type.
struct Packed {
    name: &'static str,
    is_uniform: bool,
    size: u64,
    fields: Vec<(u64, Type)>,
}

/// Three lanes with a scalar in their tail, scalars and pairs around them, a matrix, and an array: four apart in
/// std430, sixteen in std140.
fn packed_structs() -> [Packed; 2] {
    let (f32x3, s32x3) = (Type::vector(Class::F32, 3), Type::vector(Class::S32, 3));
    let mut std140 = vec![(0, f32x3), (12, F32), (16, F32X2), (24, U32), (32, s32x3), (44, S32), (48, f32x3)];
    let mut std430 = std140.clone();
    std140.extend((0..4).map(|column| (64 + 16 * column, F32X4)));
    std140.extend((0..3).map(|element| (128 + 16 * element, F32X4)));
    std140.push((176, F32));
    std430.push((60, F32));
    std430.extend((0..2).map(|column| (64 + 8 * column, F32X2)));
    std430.extend((0..5).map(|element| (80 + 4 * element, F32)));
    std430.push((112, f32x3));
    std430.push((124, U32));
    [
        Packed { name: "std140", is_uniform: true, size: 192, fields: std140 },
        Packed { name: "std430", is_uniform: false, size: 128, fields: std430 },
    ]
}

impl Packed {
    fn layout(&self, builder: &mut FunctionBuilder) -> Type {
        builder.layout_add(self.size, 16, &self.fields)
    }

    /// Every lane of the struct has a number of its own, which is the same in each of its three classes.
    fn values_store(&self, builder: &mut FunctionBuilder, place: Value, is_reversed: bool) {
        let layout = Type::layout(0);
        let mut order: Vec<usize> = (0..self.fields.len()).collect();
        if is_reversed {
            order.reverse();
        }
        for index in order {
            let (offset, field_type) = self.fields[index];
            let (class, lanes) = field_type.as_lanes().unwrap_or_else(|| (field_type.lane().expect("a scalar"), 1));
            let values: Vec<Value> = (0..lanes)
                .map(|lane| {
                    let number = offset as u32 / 4 + lane + 1;
                    let bits = if class == Class::F32 { (number as f32).to_bits() } else { number };
                    builder.integer(class, u128::from(bits))
                })
                .collect();
            let value = if lanes == 1 { values[0] } else { lanes_join(builder, class, &values) };
            let place = builder.field(layout, place, index as u32);
            builder.store(field_type, place, value);
        }
    }

    /// The bytes a CPU program's struct has after each field was stored, in either order.
    fn cpu_bytes(&self, is_reversed: bool) -> Vec<u8> {
        let mut symbols = Symbols::default();
        let main = symbols.add(SymbolKind::Function, b"packed.main");
        let write = symbols.add(SymbolKind::CFunction, b"write");
        let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
        let layout = self.layout(&mut builder);
        let zeros = builder.constant(layout, &vec![0; self.size as usize], &[]);
        let place = builder.local(layout);
        builder.copy(layout, place, zeros);
        self.values_store(&mut builder, place, is_reversed);
        let write = builder.address(write);
        let (output, size) = (builder.integer(Class::S32, 1), builder.integer(Class::U64, u128::from(self.size)));
        builder.call_c(write, Type::class(Class::S64), &[output, place, size]);
        builder.return_value(None);
        let functions = vec![builder.finish()];
        let name = format!("packed_{}_{is_reversed}", self.name);
        let ran = crate::module_run(Module { name, symbols, functions, entry: Some(0) });
        assert_eq!(ran.code, Some(0), "{}", String::from_utf8_lossy(&ran.stderr));
        ran.stdout
    }

    /// What `values_store` leaves: each lane's number, and zeros between the fields.
    fn expected(&self) -> Vec<u8> {
        let mut words = vec![0; self.size as usize / 4];
        for (offset, field_type) in &self.fields {
            let (class, lanes) = field_type.as_lanes().unwrap_or_else(|| (field_type.lane().expect("a scalar"), 1));
            for lane in 0..lanes {
                let number = *offset as u32 / 4 + lane + 1;
                words[number as usize - 1] = if class == Class::F32 { (number as f32).to_bits() } else { number };
            }
        }
        words_bytes(&words)
    }

    /// An entry that reads every field of the struct and writes its lanes as `u32` into a buffer, each at its word.
    fn reader(&self) -> Shader {
        let binding = if self.is_uniform {
            Binding::Uniform { slot: 0, value: Type::layout(0) }
        } else {
            Binding::Storage { slot: 0, element: Type::layout(0), is_written: false }
        };
        let layouts = |builder: &mut FunctionBuilder| {
            self.layout(builder);
            slice_layout(builder);
        };
        let mut shader = Draft::new()
            .parameter("packed", if self.is_uniform { POINTER } else { Type::layout(1) }, binding)
            .parameter("words", Type::layout(1), Binding::Storage { slot: 0, element: U32, is_written: true })
            .finish(Stage::Compute, (Type::VOID, Vec::new()), layouts, |_, builder| {
                let zero = builder.integer(Class::U32, 0);
                let whole = if self.is_uniform {
                    builder.parameter(0)
                } else {
                    slice_element(builder, Type::layout(1), Type::layout(0), builder.parameter(0), zero)
                };
                for (index, (offset, field_type)) in self.fields.iter().enumerate() {
                    let place = builder.field(Type::layout(0), whole, index as u32);
                    let value = builder.load(*field_type, place);
                    let lanes = field_type.as_lanes().map_or(1, |(_, lanes)| lanes);
                    for lane in 0..lanes {
                        let part = if lanes == 1 { value } else { lane_read(builder, *field_type, value, lane) };
                        let part = builder.unary(Opcode::Bitcast, U32, part);
                        let word = builder.integer(Class::U32, u128::from(*offset as u32 / 4 + lane));
                        let place = slice_element(builder, Type::layout(1), U32, builder.parameter(1), word);
                        builder.store(U32, place, part);
                    }
                }
                builder.return_value(None);
            });
        shader.workgroup = [1, 1, 1];
        shader
    }

    /// An entry that stores every field of the struct in a read-write buffer.
    fn writer(&self, is_reversed: bool) -> Shader {
        let binding = Binding::Storage { slot: 0, element: Type::layout(0), is_written: true };
        let layouts = |builder: &mut FunctionBuilder| {
            self.layout(builder);
            slice_layout(builder);
        };
        let mut shader = Draft::new().parameter("packed", Type::layout(1), binding).finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            layouts,
            |_, builder| {
                let zero = builder.integer(Class::U32, 0);
                let whole = slice_element(builder, Type::layout(1), Type::layout(0), builder.parameter(0), zero);
                self.values_store(builder, whole, is_reversed);
                builder.return_value(None);
            },
        );
        shader.workgroup = [1, 1, 1];
        shader
    }
}

/// Every field of a std140 and a std430 struct holds on the device what the CPU stored in it and the other way round,
/// whichever of a three-lane field and the scalar in its tail is stored first, R-092.
#[test]
fn packed_structs_agree_between_the_cpu_and_a_device() {
    let platform = Platform::real();
    let program = runner(&platform, "run_packed");
    for packed in packed_structs() {
        let expected = packed.expected();
        for is_reversed in [false, true] {
            let name = packed.name;
            assert_eq!(packed.cpu_bytes(is_reversed), expected, "{name} on the CPU, reversed: {is_reversed}");
            let kind = if packed.is_uniform { "uniform" } else { "read" };
            let given = vec![kind.to_owned(), bytes_write(&platform, name, &expected)];
            let reader = packed.reader();
            readers_take(name, &reader).unwrap_or_else(|error| panic!("{error}"));
            let run = |shader: &Shader, resources: &[Vec<String>]| {
                let code = shader_generate(shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
                assert!(code.sites.is_empty(), "nothing here can trap");
                compute_run(&platform, &program, (name, &shader.name), &code, resources)
                    .unwrap_or_else(|error| panic!("{error}"))
            };
            assert_eq!(run(&reader, &[given, written(expected.len())]), expected, "{name} read on the device");
            let writer = packed.writer(is_reversed);
            readers_take(&format!("{name}_written"), &writer).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(run(&writer, &[written(expected.len())]), expected, "{name} written, reversed: {is_reversed}");
        }
    }
}

/// A uniform whose array steps by less than 16 bytes is refused with the elements that work, R-092.
#[test]
fn a_uniforms_narrow_array_is_refused() {
    let shader = Draft::new().parameter("weights", POINTER, Binding::Uniform { slot: 0, value: Type::layout(1) });
    let shader = shader.finish(
        Stage::Compute,
        (Type::VOID, Vec::new()),
        |builder| {
            let array = builder.layout_add(8, 4, &[(0, F32)]);
            builder.layout_add(16, 16, &[(0, array), (8, F32)]);
        },
        |_, builder| {
            let whole = builder.field(Type::layout(1), builder.parameter(0), 0);
            let one = builder.integer(Class::U64, 1);
            let place = builder.element(F32, whole, one);
            builder.load(F32, place);
            builder.return_value(None);
        },
    );
    let rule = refusal(&shader);
    assert!(rule.contains("`f32x4[n]`"), "`{rule}` names no elements that work");
}

/// A C union, whose fields share their bytes, is refused by itself and as a struct's field, R-091.
#[test]
fn a_c_union_in_a_buffer_is_refused() {
    for is_nested in [false, true] {
        let layout = Type::layout(u32::from(is_nested));
        let shader = Draft::new().parameter("bits", POINTER, Binding::Uniform { slot: 0, value: layout });
        let shader = shader.finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            |builder| {
                let fields = [F32, U32].map(|field_type| Field { offset: 0, field_type, align: 0 });
                let union = builder.layout_add_c(4, 4, true, &fields);
                if is_nested {
                    builder.layout_add(16, 16, &[(0, union)]);
                }
            },
            |_, builder| {
                builder.load(F32, builder.parameter(0));
                builder.return_value(None);
            },
        );
        let rule = refusal(&shader);
        assert!(rule.contains("a C union"), "nested: {is_nested}: {rule}");
    }
}
