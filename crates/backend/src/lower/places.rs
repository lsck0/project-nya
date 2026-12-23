//! Locals and places, R-113: where each is and how it is read. The item "structs and places" of P1a is this file's:
//! writes, addresses, pointer reads and aggregates built from parts.

use frontend::check::{Place, Shape};

use super::{Lowerer, Storage, class_of, ir_type};
use crate::ir::Value;
use crate::ir::opcode::TrapKind;

impl Lowerer<'_, '_> {
    /// A fresh slot holding `value`.
    fn slot_of(&mut self, shape: Shape, value: Value) -> Value {
        let slot = self.builder.local(ir_type(shape));
        self.value_store(shape, slot, value);
        slot
    }

    /// Gives a parameter or `let` its value: a slot when something may write or point to it, else the value itself.
    pub(super) fn local_define(&mut self, local: u32, value: Value) {
        let shape = self.input.locals[local as usize];
        let declared = self.input.body.locals[local as usize];
        let in_memory = declared.mutable || declared.addressed;
        self.locals[local as usize] = if in_memory && !matches!(shape, Shape::Void | Shape::Never) {
            Storage::Slot(self.slot_of(shape, value))
        } else {
            Storage::Value(value)
        };
    }

    /// A place's address, or the value it is a place of, computed once, at the first row that names the place;
    /// `None` when an operand of it ended the path.
    fn place_address(&mut self, place: u32) -> Option<Value> {
        if let Some(address) = self.places[place as usize] {
            return Some(address);
        }
        let address = match self.input.body.places[place as usize] {
            Place::Local(local) => match self.locals[local as usize] {
                Storage::Slot(slot) => slot,
                // An aggregate's value is a place of its bytes.
                Storage::Value(value) => value,
                Storage::Undefined => panic!("a local is read before its `let`"),
            },
            Place::Pointee(pointer) => self.expression(pointer)?,
            Place::Field { place: object, index } => {
                let address = self.place_address(object)?;
                let object = self.input.places[object as usize];
                if object == Shape::Never {
                    // No value is there to have the field, R-060.
                    self.builder.trap(TrapKind::Unreachable, None);
                    return None;
                }
                self.builder.field(ir_type(object), address, index)
            }
            Place::Value(value) => self.expression(value)?,
            Place::Constant(integer) => self.constant_address(place, integer),
        };
        self.places[place as usize] = Some(address);
        Some(address)
    }

    /// The value a place holds: the one a value holds already, else a `load` of the class or layout.
    pub(super) fn place_read(&mut self, place: u32) -> Option<Value> {
        let is_value = match self.input.body.places[place as usize] {
            Place::Local(local) => matches!(self.locals[local as usize], Storage::Value(_)),
            Place::Value(_) => true,
            Place::Pointee(_) | Place::Field { .. } | Place::Constant(_) => false,
        };
        let address = self.place_address(place)?;
        Some(match self.input.places[place as usize] {
            shape @ (Shape::Scalar(_) | Shape::Pointer | Shape::Aggregate(_)) if !is_value => {
                self.builder.load(ir_type(shape), address)
            }
            _ => address,
        })
    }

    /// The address of a constant's bytes in read-only memory, R-113: an aggregate `const` is one, so a scalar's is the
    /// first field of a layout that holds it alone.
    fn constant_address(&mut self, place: u32, integer: u32) -> Value {
        let value_type = ir_type(self.input.places[place as usize]);
        let Some(class) = value_type.as_class() else { panic!("an integer constant's type is no scalar class") };
        let bytes = self.input.body.integers[integer as usize].to_le_bytes();
        let layout = self.builder.layout_add(u64::from(class.bytes()), class.bytes(), &[(0, value_type)]);
        let constant = self.builder.constant(layout, &bytes[..class.bytes() as usize], &[]);
        self.builder.field(layout, constant, 0)
    }

    /// `&place` and `&mut place`.
    pub(super) fn address_of(&mut self, place: u32) -> Option<Value> {
        let address = self.place_address(place)?;
        if address != Value::NONE {
            return Some(address);
        }
        // A local without bytes has no slot, and a pointer to it is never null, R-254.
        let empty = self.builder.layout_add(0, 1, &[]);
        Some(self.builder.local(empty))
    }

    /// A pointer read where its pointee is wanted, R-283: a `load` of the pointee's class or layout.
    pub(super) fn pointee_read(&mut self, pointer: Value, pointee: Shape) -> Value {
        match pointee {
            Shape::Void | Shape::Never => Value::NONE,
            _ => self.builder.load(ir_type(pointee), pointer),
        }
    }

    /// `place = value`, the place's operands before the value, R-326.
    pub(super) fn assign(&mut self, place: u32, value: u32) {
        let Some(address) = self.place_address(place) else { return };
        let Some(value) = self.expression(value) else { return };
        self.value_store(self.input.places[place as usize], address, value);
    }

    /// A struct from pairs of a field's index and its value, in written order.
    ///
    /// Each value goes into a slot of the literal's own as it is evaluated, and the whole is loaded once it is built, so
    /// no later write reaches it.
    pub(super) fn struct_make(&mut self, shape: Shape, fields: [u32; 2]) -> Option<Value> {
        let input = self.input;
        let (pairs, _) = input.body.list(fields).as_chunks::<2>();
        let Shape::Aggregate(aggregate) = shape else {
            // A struct without bytes: it has no fields, or no value, R-060, and a field's then ends the path.
            for &[_, value] in pairs {
                self.expression(value)?;
            }
            return Some(Value::NONE);
        };
        let slot = self.builder.local(ir_type(shape));
        for &[field, value] in pairs {
            let value = self.expression(value)?;
            self.part_store(aggregate, slot, field, value);
        }
        Some(self.builder.load(ir_type(shape), slot))
    }

    /// A union's variant: its tag, the first part of the layout, and its payload, the part after its index. The
    /// payload is evaluated before anything is written.
    pub(super) fn variant_make(&mut self, shape: Shape, variant: u32, payload: Option<u32>) -> Option<Value> {
        let payload = match payload {
            Some(payload) => Some(self.expression(payload)?),
            None => None,
        };
        // A union no variant of which can be built has no tag, and its payload ended the path, R-060.
        let Shape::Aggregate(aggregate) = shape else { return Some(Value::NONE) };
        let slot = self.builder.local(ir_type(shape));
        let input = self.input;
        let (_, tag_shape) = input.aggregate_parts(&input.aggregates[aggregate as usize])[0];
        let Shape::Scalar(tag_scalar) = tag_shape else { panic!("a union's first part is its tag") };
        let tag = self.builder.integer(class_of(tag_scalar), u128::from(variant));
        self.part_store(aggregate, slot, 0, tag);
        if let Some(payload) = payload {
            self.part_store(aggregate, slot, variant + 1, payload);
        }
        Some(self.builder.load(ir_type(shape), slot))
    }

    /// Writes a part of an aggregate at `place`, by its index in the layout.
    fn part_store(&mut self, aggregate: u32, place: Value, part: u32, value: Value) {
        let input = self.input;
        let (_, shape) = input.aggregate_parts(&input.aggregates[aggregate as usize])[part as usize];
        let address = self.builder.field(ir_type(Shape::Aggregate(aggregate)), place, part);
        self.value_store(shape, address, value);
    }

    /// Writes a value to an address: a scalar or pointer is stored, an aggregate copied, and one without bytes writes
    /// nothing.
    fn value_store(&mut self, shape: Shape, address: Value, value: Value) {
        if matches!(shape, Shape::Void | Shape::Never) {
            return;
        }
        let value_type = ir_type(shape);
        if value_type.as_layout().is_some() {
            self.builder.copy(value_type, address, value);
        } else {
            self.builder.store(value_type, address, value);
        }
    }

    /// `meta.element`, R-247, by the size of what `place` holds; every element without bytes is the first.
    pub(super) fn element(&mut self, place: u32, index: u32) -> Option<Value> {
        let start = self.place_address(place)?;
        let index = self.expression(index)?;
        Some(match self.input.places[place as usize] {
            Shape::Void | Shape::Never => start,
            shape => self.builder.element(ir_type(shape), start, index),
        })
    }
}
