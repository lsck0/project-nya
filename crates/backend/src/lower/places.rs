//! Locals and places, R-113: where each is and how it is read. The item "structs and places" of P1a is this file's:
//! writes, addresses, pointer reads and aggregates built from parts.

use frontend::check::{Place, Shape};

use super::{Lowerer, Storage, ir_type};
use crate::ir::Value;

impl Lowerer<'_, '_> {
    /// A fresh slot holding `value`.
    fn slot_of(&mut self, shape: Shape, value: Value) -> Value {
        let slot_type = ir_type(shape);
        let slot = self.builder.local(slot_type);
        if slot_type.as_layout().is_some() {
            self.builder.copy(slot_type, slot, value);
        } else {
            self.builder.store(slot_type, slot, value);
        }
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
                self.builder.field(ir_type(self.input.places[object as usize]), address, index)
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
    pub(super) fn address_of(&mut self, _place: u32) -> Option<Value> {
        harness::not_supported("P1a")
    }

    /// A pointer read where its pointee is wanted, R-283: a `load` of the pointee's class or layout.
    pub(super) fn pointee_read(&mut self, _pointer: Value, _pointee: Shape) -> Value {
        harness::not_supported("P1a")
    }

    /// `place = value`, the place's operands before the value, R-326.
    pub(super) fn assign(&mut self, _place: u32, _value: u32) {
        harness::not_supported("P1a")
    }

    /// A struct from pairs of a field's index and its value, in written order.
    pub(super) fn struct_make(&mut self, _shape: Shape, _fields: [u32; 2]) -> Option<Value> {
        harness::not_supported("P1a")
    }

    /// A union's variant: its tag, the first part of the layout, and its payload, the part after its index.
    pub(super) fn variant_make(&mut self, _shape: Shape, _variant: u32, _payload: Option<u32>) -> Option<Value> {
        harness::not_supported("P1a")
    }

    /// `meta.element`, R-247.
    pub(super) fn element(&mut self, _pointer: u32, _index: u32) -> Option<Value> {
        harness::not_supported("P1a")
    }
}
