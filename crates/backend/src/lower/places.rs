//! Locals and places, R-113: where each is and how it is read. The item "structs and places" of P1a is this file's:
//! writes, addresses, pointer reads and aggregates built from parts.

use frontend::check::{Place, Shape};
use frontend::lang::Scalar;

use super::{Arithmetic, Lowerer, Storage, class_of};
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, SymbolKind, Type, Value};

/// The largest zero that is a constant; storing a larger one takes less room than its bytes.
const ZERO_CONSTANT_BYTES_MAX: u64 = 256;

impl Lowerer<'_, '_> {
    /// A fresh slot holding `value`.
    pub(super) fn slot_of(&mut self, shape: Shape, value: Value) -> Value {
        let slot = self.builder.local(self.ir_type(shape));
        self.value_store(shape, slot, value);
        slot
    }

    /// Gives a parameter or `let` its value: a slot when something may write or point to it, else the value itself.
    pub(super) fn local_define(&mut self, local: u32, value: Value) {
        let shape = self.input.locals[local as usize];
        let declared = self.input.body.locals[local as usize];
        let in_memory = declared.mutable || declared.addressed;
        self.locals[local as usize] = if in_memory && !is_empty(shape) {
            Storage::Slot(self.slot_of(shape, value))
        } else {
            self.builder.lifetime_extend(value);
            Storage::Value(value)
        };
    }

    /// A place's address, or the value it is a place of, computed once, at the first row that names the place;
    /// `None` when an operand of it ended the path.
    pub(super) fn place_address(&mut self, place: u32) -> Option<Value> {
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
                // A part without bytes has no address of its own.
                if is_empty(self.input.places[place as usize]) {
                    return Some(Value::NONE);
                }
                self.builder.field(self.ir_type(object), address, index)
            }
            Place::Lane { place: object, index } => self.lane_address(place, object, index)?,
            // The vector whose lanes it names.
            Place::Swizzle { place: object, .. } => self.lanes_address(object)?,
            Place::Value(value) => self.expression(value)?,
            Place::Constant(integer) => self.constant_address(place, integer),
            Place::Named(_) if is_empty(self.input.places[place as usize]) => Value::NONE,
            Place::Named(callee) => self.named_address(callee),
        };
        self.places[place as usize] = Some(address);
        self.places_computed.push(place);
        Some(address)
    }

    /// The address of a constant's own bytes, in the data the function holds of it or under its symbol.
    fn named_address(&mut self, callee: u32) -> Value {
        let input = self.input;
        let symbol = *self.constant_symbols.entry(callee).or_insert_with(|| match input.constant(callee) {
            Some(data) => self.table.add_constant(data),
            None => {
                let name = input.callee_symbol(&input.callees[callee as usize]);
                self.table.add(SymbolKind::Constant, name.as_bytes())
            }
        });
        self.builder.address(symbol)
    }

    /// Whether what `place_address` gives of a place is its value: that of an expression, or of a local nothing writes.
    pub(super) fn is_value_place(&self, place: u32) -> bool {
        match self.input.body.places[place as usize] {
            Place::Local(local) => matches!(self.locals[local as usize], Storage::Value(_)),
            Place::Value(_) => true,
            _ => false,
        }
    }

    /// The value a place holds: the one a value holds already, else a `load` of the class or layout.
    pub(super) fn place_read(&mut self, place: u32) -> Option<Value> {
        let is_value = self.is_value_place(place);
        let address = self.place_address(place)?;
        let shape = self.input.places[place as usize];
        if let Place::Swizzle { lanes, .. } = self.input.body.places[place as usize] {
            return Some(self.swizzle_read(shape, address, lanes));
        }
        Some(match shape {
            Shape::Scalar(_) | Shape::Vector(_) | Shape::Pointer | Shape::Aggregate(_) if !is_value => {
                self.builder.load(self.ir_type(shape), address)
            }
            _ => address,
        })
    }

    /// The address of a constant's bytes in read-only memory, R-113: an aggregate `const` is one, so a scalar's is the
    /// first field of a layout that holds it alone.
    fn constant_address(&mut self, place: u32, integer: u32) -> Value {
        let value_type = self.ir_type(self.input.places[place as usize]);
        let Some(class) = value_type.as_class() else { panic!("a number constant's type is no scalar class") };
        let bytes = self.input.body.integers[integer as usize].to_le_bytes();
        let layout = self.builder.layout_add(u64::from(class.bytes()), class.bytes(), &[(0, value_type)]);
        let constant = self.builder.constant(layout, &bytes[..class.bytes() as usize], &[]);
        self.builder.field(layout, constant, 0)
    }

    /// `&place` and `&mut place`; a value that is no place is held in a slot of its own, R-185, and a place without
    /// bytes has an address nothing reads.
    pub(super) fn address_of(&mut self, place: u32) -> Option<Value> {
        let shape = self.input.places[place as usize];
        let address = match self.input.body.places[place as usize] {
            Place::Value(value) => {
                let value = self.expression(value)?;
                if !is_empty(shape) {
                    return Some(self.slot_of(shape, value));
                }
                value
            }
            _ => self.place_address(place)?,
        };
        let is_pointee = matches!(self.input.body.places[place as usize], Place::Pointee(_));
        Some(if is_empty(shape) && !is_pointee { self.dangling(shape) } else { address })
    }

    /// An aligned address of no bytes, `meta.dangling`: a constant of no size.
    pub(super) fn dangling(&mut self, pointee: Shape) -> Value {
        let align = match pointee {
            Shape::Void | Shape::Never => 1,
            Shape::Scalar(scalar) => class_of(scalar).bytes(),
            Shape::Vector(lanes) => lanes.bytes(),
            Shape::Pointer => self.input.pointer_bytes,
            Shape::Aggregate(index) => self.input.aggregates[index as usize].align,
        };
        let part = Type::class(Class::U8);
        let layout = self.builder.layout_add(u64::from(align), align, &[(0, part)]);
        let constant = self.builder.constant_zero(layout, align);
        self.builder.field(layout, constant, 0)
    }

    /// Writes a value of a shape at an address.
    pub(super) fn value_store(&mut self, shape: Shape, address: Value, value: Value) {
        let written = self.ir_type(shape);
        if is_empty(shape) {
            return;
        }
        if written.as_layout().is_some() {
            self.builder.copy(written, address, value);
        } else {
            self.builder.store(written, address, value);
        }
    }

    /// A pointer read where its pointee is wanted, R-283: a `load` of the pointee's class or layout.
    pub(super) fn pointee_read(&mut self, pointer: Value, pointee: Shape) -> Value {
        if is_empty(pointee) { Value::NONE } else { self.builder.load(self.ir_type(pointee), pointer) }
    }

    /// `place = value`, the place's operands before the value, R-326.
    pub(super) fn assign(&mut self, place: u32, value: u32) {
        let Some(address) = self.place_address(place) else { return };
        let Some(value) = self.expression(value) else { return };
        let shape = self.input.places[place as usize];
        match self.input.body.places[place as usize] {
            Place::Swizzle { lanes, .. } => self.swizzle_write(shape, address, lanes, value),
            _ => self.value_store(shape, address, value),
        }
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
        let slot = self.builder.local(self.ir_type(shape));
        for &[field, value] in pairs {
            let value = self.expression(value)?;
            self.part_store(aggregate, slot, field, value);
        }
        Some(self.builder.load(self.ir_type(shape), slot))
    }

    /// A tuple of shape `from` as the aggregate `to`, each part converted to the one at its place, R-279: a number
    /// widened, a tuple in it part by part, and anything else as it is.
    pub(super) fn parts_convert(&mut self, from: Shape, value: Value, to: u32) -> Value {
        let input = self.input;
        let Shape::Aggregate(index) = from else { panic!("a tuple with parts to convert has bytes") };
        let (held, wanted) = (input.aggregates[index as usize], input.aggregates[to as usize]);
        let written = self.ir_type(Shape::Aggregate(to));
        let slot = self.builder.local(written);
        let parts = input.aggregate_parts(&held).iter().zip(input.aggregate_parts(&wanted));
        for (part, (&(_, from_part), &(_, to_part))) in parts.enumerate() {
            if is_empty(from_part) {
                continue;
            }
            let place = self.builder.field(self.ir_type(from), value, part as u32);
            let read = self.builder.load(self.ir_type(from_part), place);
            let converted = match (from_part, to_part) {
                (Shape::Scalar(_), Shape::Scalar(scalar)) if from_part != to_part => self.widen(read, scalar),
                (Shape::Aggregate(_), Shape::Aggregate(inner)) if from_part != to_part => {
                    self.parts_convert(from_part, read, inner)
                }
                _ => read,
            };
            self.part_store(to, slot, part as u32, converted);
        }
        self.builder.load(written, slot)
    }

    /// A union's variant: its tag, the first part of the layout, and its payload, the part after its index. The
    /// payload is evaluated before anything is written.
    pub(super) fn variant_make(&mut self, shape: Shape, variant: u32, payload: Option<u32>) -> Option<Value> {
        let payload = match payload {
            Some(payload) => Some(self.expression(payload)?),
            None => None,
        };
        // A `?*T` is its payload, or the null address, R-254.
        if shape == Shape::Pointer {
            return Some(payload.unwrap_or_else(|| self.zero(shape)));
        }
        // A union no variant of which can be built has no tag, and its payload ended the path, R-060.
        let Shape::Aggregate(aggregate) = shape else { return Some(Value::NONE) };
        let slot = self.builder.local(self.ir_type(shape));
        match self.input.niche(aggregate) {
            // The payload of a `some` over a niche begins with bits that are none of `none`'s, R-330.
            Some(none) if payload.is_none() => {
                let class = self.tag_class(shape);
                let none = self.builder.integer(class, none);
                let place = self.niche_place(aggregate, slot);
                self.builder.store(Type::class(class), place, none);
            }
            Some(_) => {}
            None => {
                let tag = self.builder.integer(self.tag_class(shape), u128::from(variant));
                self.part_store(aggregate, slot, 0, tag);
            }
        }
        if let Some(payload) = payload {
            self.part_store(aggregate, slot, variant + 1, payload);
        }
        Some(self.builder.load(self.ir_type(shape), slot))
    }

    /// Writes a part of an aggregate at `place`, by its index in the layout.
    fn part_store(&mut self, aggregate: u32, place: Value, part: u32, value: Value) {
        let input = self.input;
        let (_, shape) = input.aggregate_parts(&input.aggregates[aggregate as usize])[part as usize];
        let address = self.builder.field(self.ir_type(Shape::Aggregate(aggregate)), place, part);
        self.value_store(shape, address, value);
    }

    /// Where the bits stand that tell the `none` of the option over a niche at `place`, R-330: its payload, or the first
    /// field of the struct that is its payload.
    pub(super) fn niche_place(&mut self, option: u32, place: Value) -> Value {
        let input = self.input;
        let (_, payload) = input.aggregate_parts(&input.aggregates[option as usize])[1];
        let held = self.builder.field(self.ir_type(Shape::Aggregate(option)), place, 1);
        if matches!(payload, Shape::Aggregate(_)) { self.builder.field(self.ir_type(payload), held, 0) } else { held }
    }

    /// The class of a union's tag, the first part of its layout.
    pub(super) fn tag_class(&self, shape: Shape) -> Class {
        let Shape::Aggregate(index) = shape else { panic!("a union with variants has a tag") };
        match self.input.aggregate_parts(&self.input.aggregates[index as usize]) {
            [(_, Shape::Scalar(tag)), ..] => class_of(*tag),
            _ => panic!("a union's first part is its tag"),
        }
    }

    /// `meta.storage_literal` over a storage: each element at its index, R-280.
    pub(super) fn elements_make(&mut self, shape: Shape, elements: [u32; 2]) -> Option<Value> {
        let input = self.input;
        let items = input.body.list(elements);
        if items.first().is_some_and(|&item| self.wanted_shape(item) == Shape::Scalar(Scalar::B1)) {
            return self.bits_make(self.ir_type(shape), items);
        }
        let slot = (!is_empty(shape)).then(|| self.builder.local(self.ir_type(shape)));
        for (index, &element) in items.iter().enumerate() {
            let value = self.expression(element)?;
            let part = self.wanted_shape(element);
            if let Some(slot) = slot {
                let index = self.builder.integer(Class::U64, index as u128);
                let address = self.builder.element(self.ir_type(part), slot, index);
                self.value_store(part, address, value);
            }
        }
        Some(slot.map_or(Value::NONE, |slot| self.builder.load(self.ir_type(shape), slot)))
    }

    /// `meta.zero`, R-117: a constant of zero bytes, or past `ZERO_CONSTANT_BYTES_MAX` a slot filled word by
    /// word where that is no shader's.
    pub(super) fn zero(&mut self, shape: Shape) -> Value {
        let (size, align) = match shape {
            Shape::Void | Shape::Never => return Value::NONE,
            Shape::Scalar(scalar) => (u64::from(class_of(scalar).bytes()), class_of(scalar).bytes()),
            Shape::Vector(lanes) => (u64::from(lanes.bytes()), lanes.bytes()),
            Shape::Pointer => (self.input.pointer_bytes.into(), self.input.pointer_bytes),
            Shape::Aggregate(index) => {
                let layout = self.input.aggregates[index as usize];
                (layout.size, layout.align)
            }
        };
        // A shader reaches a struct's bytes by its fields alone, so none of its slots is filled by words.
        if size <= ZERO_CONSTANT_BYTES_MAX || self.arithmetic == Arithmetic::Wrapping {
            return self
                .builder
                .constant_zero(self.ir_type(shape), u32::try_from(size).expect("a zero constant's bytes fit 32 bits"));
        }
        let word = match align {
            1 => Scalar::U8,
            2 => Scalar::U16,
            4 => Scalar::U32,
            _ => Scalar::U64,
        };
        let slot = self.builder.local(self.ir_type(shape));
        let value = self.builder.integer(class_of(word), 0);
        self.fill(Shape::Scalar(word), slot, size / u64::from(class_of(word).bytes()), value);
        self.builder.load(self.ir_type(shape), slot)
    }

    /// A storage of copies of one value, evaluated once whatever their count, R-280.
    pub(super) fn filled(&mut self, shape: Shape, value: u32, count: u32) -> Option<Value> {
        let part = self.wanted_shape(value);
        let value = self.expression(value)?;
        if is_empty(shape) || is_empty(part) {
            return Some(Value::NONE);
        }
        let slot = self.builder.local(self.ir_type(shape));
        self.fill(part, slot, self.input.body.integers[count as usize] as u64, value);
        Some(self.builder.load(self.ir_type(shape), slot))
    }

    /// Stores `value` at each of the `count` elements from `start` on, at least one.
    fn fill(&mut self, element: Shape, start: Value, count: u64, value: Value) {
        let class = self.count_class();
        let first = self.builder.integer(class, 0);
        let count = self.builder.integer(class, u128::from(count));
        let index = self.count_begin(first);
        let offset = match class {
            Class::U64 => index.value,
            _ => self.builder.unary(Opcode::Convert, Type::class(Class::U64), index.value),
        };
        let address = self.builder.element(self.ir_type(element), start, offset);
        self.value_store(element, address, value);
        let one = self.builder.integer(class, 1);
        let next = self.builder.binary(Opcode::AddWrap, Type::class(class), index.value, one);
        let more = self.builder.compare(Opcode::CompareLess, next, count);
        self.count_end(index, more, next);
    }

    /// A packed storage of `b1`s, R-277: every value first, in order, then each word of 64 of them.
    fn bits_make(&mut self, storage: Type, items: &[u32]) -> Option<Value> {
        let word_type = Type::class(Class::U64);
        let values: Option<Vec<Value>> = items.iter().map(|&item| self.expression(item)).collect();
        let values = values?;
        let slot = self.builder.local(storage);
        for (index, bits) in values.chunks(64).enumerate() {
            let mut word = self.builder.integer(Class::U64, 0);
            for (position, &bit) in bits.iter().enumerate() {
                let bit = self.builder.unary(Opcode::Convert, word_type, bit);
                let position = self.builder.integer(Class::U64, position as u128);
                let placed = self.builder.binary(Opcode::ShiftLeft, word_type, bit, position);
                word = self.builder.binary(Opcode::BitOr, word_type, word, placed);
            }
            let index = self.builder.integer(Class::U64, index as u128);
            let address = self.builder.element(word_type, slot, index);
            self.builder.store(word_type, address, word);
        }
        Some(self.builder.load(storage, slot))
    }

    /// The word that holds a packed storage's bit, and the bit's position in it, `index` modulo 64, R-277.
    fn bit_place(&mut self, storage: Value, index: Value) -> (Value, Value) {
        let word_type = Type::class(Class::U64);
        let shift = self.builder.integer(Class::U64, 6);
        let word = self.builder.binary(Opcode::ShiftRight, word_type, index, shift);
        let mask = self.builder.integer(Class::U64, 63);
        (self.builder.element(word_type, storage, word), self.builder.binary(Opcode::BitAnd, word_type, index, mask))
    }

    /// `meta.storage_bit`, unchecked as `meta.element` is.
    pub(super) fn bit_read(&mut self, storage: u32, index: u32, site: u32) -> Option<Value> {
        let word_type = Type::class(Class::U64);
        let (storage, index) = (self.expression(storage)?, self.expression(index)?);
        let outer = self.builder.site_set(site);
        let (address, position) = self.bit_place(storage, index);
        let word = self.builder.load(word_type, address);
        let shifted = self.builder.binary(Opcode::ShiftRight, word_type, word, position);
        self.builder.site_set(outer);
        let one = self.builder.integer(Class::U64, 1);
        let bit = self.builder.binary(Opcode::BitAnd, word_type, shifted, one);
        let truth = self.builder.compare(Opcode::Equal, bit, one);
        Some(self.builder.unary(Opcode::Convert, Type::class(Class::B8), truth))
    }

    /// `meta.storage_bit_set`: clears the bit's slot, then sets it to the value.
    pub(super) fn bit_write(&mut self, arguments: [u32; 2], site: u32) -> Option<Value> {
        let word_type = Type::class(Class::U64);
        let input = self.input;
        let &[storage, index, value] = input.body.list(arguments) else {
            panic!("a bit is written over three arguments")
        };
        let storage = self.expression(storage)?;
        let index = self.expression(index)?;
        let value = self.expression(value)?;
        let outer = self.builder.site_set(site);
        let (address, position) = self.bit_place(storage, index);
        let one = self.builder.integer(Class::U64, 1);
        let slot = self.builder.binary(Opcode::ShiftLeft, word_type, one, position);
        let value = self.builder.unary(Opcode::Convert, word_type, value);
        let placed = self.builder.binary(Opcode::ShiftLeft, word_type, value, position);
        self.builder.site_set(outer);
        let word = self.builder.load(word_type, address);
        // Setting the slot, then flipping it, clears it.
        let set = self.builder.binary(Opcode::BitOr, word_type, word, slot);
        let cleared = self.builder.binary(Opcode::BitXor, word_type, set, slot);
        let written = self.builder.binary(Opcode::BitOr, word_type, cleared, placed);
        self.builder.store(word_type, address, written);
        Some(Value::NONE)
    }

    /// `meta.element`, R-247, whose pointee's shape is the row's: a step over no bytes stays where it is.
    pub(super) fn element(&mut self, row: u32, pointer: u32, index: u32) -> Option<Value> {
        let pointer = self.expression(pointer)?;
        let index = self.expression(index)?;
        let pointee = self.input.pointee(row);
        Some(if is_empty(pointee) { pointer } else { self.builder.element(self.ir_type(pointee), pointer, index) })
    }
}

/// Whether a value of the shape has no bytes.
pub(super) fn is_empty(shape: Shape) -> bool {
    matches!(shape, Shape::Void | Shape::Never)
}
