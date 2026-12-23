//! Vectors and matrices, R-045: a matrix is an aggregate of its columns, so its operators run column by column, and a
//! lane is reached through memory, since nya IR has no row for one, a slot LLVM keeps in a register.

use frontend::check::Shape;
use frontend::lang::{Intrinsic, Lanes, Operation};

use super::places::is_empty;
use super::{Lowerer, class_of};
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, Type, Value};

/// A vector's or a matrix's column's IR type.
pub(super) fn vector_type(lanes: Lanes) -> Type {
    Type::vector(class_of(lanes.lane), u32::from(lanes.count))
}

impl Lowerer<'_, '_> {
    /// The vectors a value of the shape is made of: a vector's own, or a matrix's columns; `None` for any other shape.
    fn columns_of(&self, shape: Shape) -> Option<(Lanes, u32)> {
        match shape {
            Shape::Vector(lanes) => Some((lanes, 1)),
            Shape::Aggregate(index) => {
                let layout = &self.input.aggregates[index as usize];
                match self.input.aggregate_parts(layout) {
                    [(_, Shape::Vector(lanes)), rest @ ..] => Some((*lanes, 1 + rest.len() as u32)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The vector at an index of a vector or matrix.
    fn column(&mut self, shape: Shape, value: Value, column: u32) -> Value {
        // One count for every lane stands for itself in each column, R-116.
        if let Shape::Vector(_) | Shape::Scalar(_) = shape {
            return value;
        }
        let Some((lanes, _)) = self.columns_of(shape) else { panic!("a value of columns is a vector or a matrix") };
        let place = self.builder.field(self.ir_type(shape), value, column);
        self.builder.load(vector_type(lanes), place)
    }

    /// A vector or matrix from what `make` gives for each of its columns.
    fn columns_make(&mut self, shape: Shape, mut make: impl FnMut(&mut Self, u32) -> Value) -> Value {
        if let Shape::Vector(_) = shape {
            return make(self, 0);
        }
        let Some((lanes, count)) = self.columns_of(shape) else { panic!("a value of columns is a vector or a matrix") };
        let slot = self.builder.local(self.ir_type(shape));
        for column in 0..count {
            let value = make(self, column);
            let place = self.builder.field(self.ir_type(shape), slot, column);
            self.builder.store(vector_type(lanes), place, value);
        }
        self.builder.load(self.ir_type(shape), slot)
    }

    /// The place of a lane whose index the compiler knows.
    fn lane_place(&mut self, lanes: Lanes, vector: Value, lane: u32) -> Value {
        let index = self.builder.integer(Class::U64, u128::from(lane));
        self.builder.element(Type::class(class_of(lanes.lane)), vector, index)
    }

    /// A vector whose lanes are `values`, in order.
    fn vector_make(&mut self, lanes: Lanes, values: &[Value]) -> Value {
        let slot = self.builder.local(vector_type(lanes));
        for (lane, &value) in values.iter().enumerate() {
            let place = self.lane_place(lanes, slot, lane as u32);
            self.builder.store(Type::class(class_of(lanes.lane)), place, value);
        }
        self.builder.load(vector_type(lanes), slot)
    }

    /// The lanes `chosen` of the vector at a place, in that order.
    fn lanes_load(&mut self, lanes: Lanes, vector: Value, chosen: impl Iterator<Item = u32>) -> Vec<Value> {
        chosen
            .map(|lane| {
                let place = self.lane_place(lanes, vector, lane);
                self.builder.load(Type::class(class_of(lanes.lane)), place)
            })
            .collect()
    }

    /// Every lane of a vector.
    fn lanes_of(&mut self, lanes: Lanes, vector: Value) -> Vec<Value> {
        let slot = self.builder.local(vector_type(lanes));
        self.builder.store(vector_type(lanes), slot, vector);
        self.lanes_load(lanes, slot, 0..u32::from(lanes.count))
    }

    /// `.{ ... }` as a vector or matrix: the lanes of its values in order, column by column, R-045.
    pub(super) fn lanes_make(&mut self, shape: Shape, parts: [u32; 2]) -> Option<Value> {
        let input = self.input;
        let items = input.body.list(parts);
        let Some((lanes, _)) = self.columns_of(shape) else { panic!("lanes make a vector or a matrix") };
        let is_columns = items.iter().all(|&item| self.wanted_shape(item) == Shape::Vector(lanes));
        let values = self.list(parts)?;
        if is_columns {
            return Some(self.columns_make(shape, |_, column| values[column as usize]));
        }
        let mut each = Vec::new();
        for (&item, value) in items.iter().zip(values) {
            match self.wanted_shape(item) {
                Shape::Vector(held) => each.extend(self.lanes_of(held, value)),
                _ => each.push(value),
            }
        }
        let count = usize::from(lanes.count);
        Some(self.columns_make(shape, |lowerer, column| {
            let first = column as usize * count;
            lowerer.vector_make(lanes, &each[first..first + count])
        }))
    }

    /// An index of any integer type as a `u64` below `count`, trapping `bounds` at the byte `site`, R-278.
    pub(super) fn lane_index(&mut self, index: u32, count: u32, site: u32) -> Option<Value> {
        let Shape::Scalar(scalar) = self.wanted_shape(index) else { panic!("an index is an integer") };
        let value = self.expression(index)?;
        // Read as unsigned, a negative index is past every count.
        let unsigned = match scalar.bits() {
            8 => Class::U8,
            16 => Class::U16,
            32 => Class::U32,
            64 => Class::U64,
            _ => Class::U128,
        };
        let outer = self.builder.site_set(site);
        let value =
            if scalar.is_signed() { self.builder.unary(Opcode::Bitcast, Type::class(unsigned), value) } else { value };
        let bound = self.builder.integer(unsigned, u128::from(count));
        let is_inside = self.builder.compare(Opcode::CompareLess, value, bound);
        self.builder.check(is_inside, TrapKind::Bounds, None);
        self.builder.site_set(outer);
        Some(match unsigned {
            Class::U64 => value,
            Class::U128 => self.builder.unary(Opcode::ConvertWrap, Type::class(Class::U64), value),
            _ => self.builder.unary(Opcode::Convert, Type::class(Class::U64), value),
        })
    }

    /// The place of the vector or matrix `object` is, for a lane of it: its own, or a slot holding its value.
    pub(super) fn lanes_address(&mut self, object: u32) -> Option<Value> {
        let shape = self.input.places[object as usize];
        if !self.is_value_place(object) || matches!(shape, Shape::Aggregate(_)) {
            return self.place_address(object);
        }
        let value = self.place_address(object)?;
        Some(if is_empty(shape) { value } else { self.slot_of(shape, value) })
    }

    /// The place of a vector's lane or a matrix's column.
    pub(super) fn lane_address(&mut self, place: u32, object: u32, index: u32) -> Option<Value> {
        let address = self.lanes_address(object)?;
        let index = self.expression(index)?;
        Some(self.builder.element(self.ir_type(self.input.places[place as usize]), address, index))
    }

    pub(super) fn swizzle_read(&mut self, shape: Shape, vector: Value, chosen: [u8; 4]) -> Value {
        let Shape::Vector(lanes) = shape else { panic!("a swizzle reads a vector") };
        let values = self.lanes_load(lanes, vector, chosen.into_iter().take(lanes.count.into()).map(u32::from));
        self.vector_make(lanes, &values)
    }

    pub(super) fn swizzle_write(&mut self, shape: Shape, vector: Value, chosen: [u8; 4], value: Value) {
        let Shape::Vector(lanes) = shape else { panic!("a swizzle writes a vector") };
        for (lane, value) in chosen.into_iter().zip(self.lanes_of(lanes, value)) {
            let place = self.lane_place(lanes, vector, u32::from(lane));
            self.builder.store(Type::class(class_of(lanes.lane)), place, value);
        }
    }

    /// An intrinsic over vectors or matrices, a scalar operand standing for each lane; `None` where no operand has
    /// lanes.
    pub(super) fn lanes_intrinsic(
        &mut self,
        intrinsic: Intrinsic,
        arguments: [u32; 2],
        values: &[Value],
    ) -> Option<Value> {
        let input = self.input;
        let shapes: Vec<Shape> = input.body.list(arguments).iter().map(|&item| self.wanted_shape(item)).collect();
        let whole = shapes.iter().copied().find(|&shape| self.columns_of(shape).is_some())?;
        let (lanes, count) = self.columns_of(whole)?;
        let operands: Vec<(Shape, Value)> = shapes
            .iter()
            .zip(values)
            .enumerate()
            .map(|(index, (&shape, &value))| match shape {
                // One count shifts every lane, and has a type of its own, R-116.
                Shape::Scalar(_) if index == 1 && intrinsic.operation.is_shift() => (shape, value),
                Shape::Scalar(_) => {
                    let every = vec![value; usize::from(lanes.count)];
                    (Shape::Vector(lanes), self.vector_make(lanes, &every))
                }
                _ => (shape, value),
            })
            .collect();
        let opcode = self.opcode(intrinsic.operation);
        let vector = vector_type(lanes);
        let apply = |lowerer: &mut Self, column: u32| {
            let each: Vec<Value> =
                operands.iter().map(|&(shape, value)| lowerer.column(shape, value, column)).collect();
            match each[..] {
                [operand] => lowerer.builder.unary(opcode, vector, operand),
                [left, right] if intrinsic.operation.is_compare() => lowerer.builder.compare(opcode, left, right),
                [left, right] => lowerer.builder.binary(opcode, vector, left, right),
                _ => panic!("an operator takes one or two vectors"),
            }
        };
        if !intrinsic.operation.is_compare() {
            return Some(self.columns_make(whole, apply));
        }
        // Whole values are equal when every lane is, and differ when any does.
        let (reduce, join) = match intrinsic.operation {
            Operation::NotEqual => (Opcode::ReduceOr, Opcode::BitOr),
            _ => (Opcode::ReduceAnd, Opcode::BitAnd),
        };
        let answer_type = Type::class(Class::B1);
        let mut answer = None;
        for column in 0..count {
            let compared = apply(self, column);
            let reduced = self.builder.unary(reduce, answer_type, compared);
            answer = Some(match answer {
                Some(before) => self.builder.binary(join, answer_type, before, reduced),
                None => reduced,
            });
        }
        answer.map(|answer| self.builder.unary(Opcode::Convert, Type::class(Class::B8), answer))
    }

    /// The matrix product, R-045: each sum adds its products first to last, every step rounded, never fused.
    pub(super) fn product(&mut self, shape: Shape, left: u32, right: u32, site: u32) -> Option<Value> {
        let shapes = [left, right].map(|side| self.wanted_shape(side));
        let (left, right) = (self.expression(left)?, self.expression(right)?);
        let outer = self.builder.site_set(site);
        let Some((lanes, _)) = self.columns_of(shape) else { panic!("a product is a vector or a matrix") };
        let value = if let [Shape::Vector(_), _] = shapes {
            // A row times a matrix: its product with each column, summed.
            let sums: Vec<Value> = (0..u32::from(lanes.count))
                .map(|column| {
                    let column = self.column(shapes[1], right, column);
                    let products = self.builder.binary(Opcode::FloatMultiply, vector_type(lanes), left, column);
                    let each = self.lanes_of(lanes, products);
                    self.sum(Type::class(class_of(lanes.lane)), &each)
                })
                .collect();
            self.vector_make(lanes, &sums)
        } else {
            let columns: Vec<Value> =
                (0..u32::from(lanes.count)).map(|column| self.column(shapes[0], left, column)).collect();
            self.columns_make(shape, |lowerer, column| {
                let factors = lowerer.column(shapes[1], right, column);
                let factors = lowerer.lanes_of(lanes, factors);
                let products: Vec<Value> = columns
                    .iter()
                    .zip(factors)
                    .map(|(&column, factor)| {
                        let every = lowerer.vector_make(lanes, &vec![factor; usize::from(lanes.count)]);
                        lowerer.builder.binary(Opcode::FloatMultiply, vector_type(lanes), column, every)
                    })
                    .collect();
                lowerer.sum(vector_type(lanes), &products)
            })
        };
        self.builder.site_set(outer);
        Some(value)
    }

    /// The sum of floats, first to last.
    fn sum(&mut self, value_type: Type, values: &[Value]) -> Value {
        let (&first, rest) = values.split_first().expect("a sum has a term");
        rest.iter().fold(first, |sum, &value| self.builder.binary(Opcode::FloatAdd, value_type, sum, value))
    }
}
