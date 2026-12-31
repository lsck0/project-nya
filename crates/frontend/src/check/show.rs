//! A constant's evaluated value as the literal that would give it, for `-compiler_dump check`.
//!
//! 1. `constant_value_format` takes the constant's value from its evaluation.
//! 2. `value_format` picks the form by the type's layout: a number, a list of lanes or elements, a pointer, a struct
//!    with its fields or a union with its variant.
//! 3. The function of that form reads the bytes with `number_read` and `pointer_read` and formats each part as a value.

use super::enums::EnumSignature;
use super::generics::{Members, members_of};
use super::input::instance_symbol;
use super::types::count_type;
use super::{Db, Type, TypeKey, type_name};
use crate::database::{self as queries, Declaration, Instance, name_text};
use crate::interpret::{Pointer, Value};
use crate::lang::{Lanes, Scalar};
use crate::layout::{LayoutKind, type_layout};
use xxhash_rust::xxh3::Xxh3;

/// The pointers a shown value follows, one into another.
const DEPTH_MAX: u32 = 8;
/// The elements of a list and the bytes of a string shown; the rest is their count.
const ELEMENTS_MAX: u64 = 32;

/// The value of a constant whose value a body gives, `None` for one without a value and for any other declaration.
pub(super) fn constant_value_format(db: Db<'_>, declaration: Declaration) -> Option<String> {
    let written = queries::declaration_signature(db, declaration).constant()?;
    let evaluation = queries::constant_value(db, Instance::of(db, declaration));
    let value = evaluation.outcome.as_ref().ok()?;
    Some(ValueFormatter { db, value }.value_format(written, ValueAddress { object: 0, offset: 0, depth: 0 }))
}

/// A value as a message writes it: whole where it is short and names no type of a file under arguments, whose name
/// leads back to the value, else as a symbol does.
pub(super) fn value_shown(db: Db<'_>, written: Type, value: &Value) -> String {
    let is_of_instance =
        |part: Type| part.as_declared(db).is_some_and(|(declaration, _)| declaration.file(db).is_instance());
    let mut leads_back = is_of_instance(written);
    written.parts_visit(db, &mut |part| leads_back |= is_of_instance(part));
    if !leads_back {
        let text = ValueFormatter { db, value }.value_format(written, ValueAddress { object: 0, offset: 0, depth: 0 });
        if text.len() <= SYMBOL_VALUE_BYTES_MAX {
            return text;
        }
    }
    value_symbol(db, written, value)
}

/// A value as a symbol writes it, R-025: a number, an enum's value or a short string by its text, any other by the hash
/// of its canonical form, R-289.
pub(super) fn value_symbol(db: Db<'_>, written: Type, value: &Value) -> String {
    let is_string = written
        .as_declared(db)
        .is_some_and(|(declaration, _)| queries::language_item(db, "string") == Some(declaration));
    if is_string || matches!(type_layout(db, written).kind, LayoutKind::Scalar(_)) {
        let text = ValueFormatter { db, value }.value_format(written, ValueAddress { object: 0, offset: 0, depth: 0 });
        // A string longer than is shown and a number that is none have no text of their own.
        if text.len() <= SYMBOL_VALUE_BYTES_MAX && !text.contains("...") && text != "NaN" {
            return text;
        }
    }
    let mut hasher = Xxh3::new();
    for object in value.objects() {
        hasher.update(&(object.bytes.len() as u64).to_le_bytes());
        hasher.update(&object.bytes);
        object.initialized.iter().for_each(|bits| hasher.update(&bits.to_le_bytes()));
        hasher.update(&(object.pointers.len() as u64).to_le_bytes());
        for pointer in &object.pointers {
            hasher.update(&pointer.offset.to_le_bytes());
            hasher.update(&pointer.target.to_le_bytes());
            hasher.update(&pointer.object.to_le_bytes());
        }
        let function = object.function.map(|function| instance_symbol(db, function)).unwrap_or_default();
        hasher.update(&(function.len() as u64).to_le_bytes());
        hasher.update(function.as_bytes());
    }
    format!("#{:032x}", hasher.digest128())
}

/// The longest text of a value in a symbol.
const SYMBOL_VALUE_BYTES_MAX: usize = 64;

/// Where a part of the value stands, and how many pointers led there.
#[derive(Clone, Copy)]
struct ValueAddress {
    object: u32,
    offset: u64,
    depth: u32,
}

const _: () = assert!(size_of::<ValueAddress>() == 16);

impl ValueAddress {
    fn offset_by(self, bytes: u64) -> Self {
        Self { offset: self.offset + bytes, ..self }
    }
}

struct ValueFormatter<'shown> {
    db: Db<'shown>,
    value: &'shown Value,
}

impl ValueFormatter<'_> {
    fn value_format(&self, written: Type, address: ValueAddress) -> String {
        if let Some(text) = self.string_format(written, address) {
            return text;
        }
        let layout = type_layout(self.db, written);
        match &layout.kind {
            LayoutKind::Scalar(scalar) => match members_of(self.db, written) {
                Members::Values(signature) => self.enum_format(&signature, address),
                _ => self.scalar_format(*scalar, address),
            },
            LayoutKind::Lanes(lanes) => self.lanes_format(*lanes, address),
            LayoutKind::Pointer if written.is_optional_pointer(self.db) => {
                self.optional_pointer_format(written, address)
            }
            // A function value begins with its code's address, R-053.
            LayoutKind::Pointer | LayoutKind::Function => self.pointer_format(written, address),
            LayoutKind::Struct { offsets } => self.struct_format(written, offsets, address),
            LayoutKind::Union { tag, payload_offset } => self.union_format(written, *tag, *payload_offset, address),
            LayoutKind::Niche { tag } => self.niche_option_format(written, *tag, address),
            // Nothing says which member it holds.
            LayoutKind::Overlaid => format!("{}.{{ ... }}", type_name(self.db, written)),
            LayoutKind::Storage => self.storage_format(written, address),
            LayoutKind::Empty | LayoutKind::Never | LayoutKind::Cyclic | LayoutKind::TooLarge => {
                format!("{}.{{}}", type_name(self.db, written))
            }
        }
    }

    /// The little-endian number in `count` bytes, `None` where one is unwritten.
    fn number_read(&self, address: ValueAddress, count: u32) -> Option<u128> {
        let object = &self.value.objects()[address.object as usize];
        let (start, end) = (address.offset as usize, address.offset as usize + count as usize);
        if !object.is_written(start, end) {
            return None;
        }
        let mut bytes = [0; 16];
        bytes[..count as usize].copy_from_slice(&object.bytes[start..end]);
        Some(u128::from_le_bytes(bytes))
    }

    fn pointer_read(&self, address: ValueAddress) -> Option<Pointer> {
        let pointers = &self.value.objects()[address.object as usize].pointers;
        pointers.iter().copied().find(|pointer| pointer.offset == address.offset)
    }

    fn scalar_format(&self, scalar: Scalar, address: ValueAddress) -> String {
        let Some(bits) = self.number_read(address, scalar.bytes()) else { return "unwritten".to_owned() };
        match scalar {
            Scalar::F32 => f32::from_bits(bits as u32).to_string(),
            Scalar::F64 => f64::from_bits(bits as u64).to_string(),
            _ if scalar.is_boolean() => (bits != 0).to_string(),
            _ if scalar.is_signed() => {
                let unused = 128 - scalar.bits();
                ((bits << unused) as i128 >> unused).to_string()
            }
            _ => bits.to_string(),
        }
    }

    /// An enum's value by its name, and one that an open enum does not name by its integer.
    fn enum_format(&self, enumeration: &EnumSignature, address: ValueAddress) -> String {
        let bits = self.number_read(address, enumeration.backing.bytes());
        match enumeration.values.iter().find(|value| Some(value.bits) == bits) {
            Some(value) => format!(".{}", name_text(self.db, value.name)),
            None => self.scalar_format(enumeration.backing, address),
        }
    }

    fn lanes_format(&self, lanes: Lanes, address: ValueAddress) -> String {
        let size = u64::from(lanes.lane.bytes());
        let column_count = u64::from(lanes.columns);
        let column_size = u64::from(lanes.bytes());
        let mut shown = Vec::new();
        for column in 0..column_count {
            for lane in 0..u64::from(lanes.count) {
                shown.push(self.scalar_format(lanes.lane, address.offset_by(column * column_size + lane * size)));
            }
        }
        format!(".{{ {} }}", shown.join(", "))
    }

    fn pointer_format(&self, written: Type, address: ValueAddress) -> String {
        let Some(pointer) = self.pointer_read(address) else { return ".none".to_owned() };
        let target = ValueAddress { object: pointer.object, offset: pointer.target, depth: address.depth + 1 };
        if let Some(function) = self.value.objects()[target.object as usize].function {
            return instance_symbol(self.db, function);
        }
        let pointee = written.pointee(self.db);
        match pointee {
            Some((pointee, _)) if target.depth <= DEPTH_MAX && self.value_fits(pointee, target) => {
                format!("&{}", self.value_format(pointee, target))
            }
            _ => "&...".to_owned(),
        }
    }

    /// A `?*T` by its variant, which the address tells without a tag, R-254.
    fn optional_pointer_format(&self, written: Type, address: ValueAddress) -> String {
        let Members::Variants(variants) = members_of(self.db, written) else { return type_name(self.db, written) };
        let payload = variants.iter().find_map(|variant| variant.payload);
        match payload.filter(|_| self.pointer_read(address).is_some()) {
            Some(payload) => format!(".some({})", self.pointer_format(payload, address)),
            None => ".none".to_owned(),
        }
    }

    /// A `?T` over a type with a niche, whose bits are `none`, R-330.
    fn niche_option_format(&self, written: Type, tag: Scalar, address: ValueAddress) -> String {
        let payload = written.optional_payload(self.db);
        let niche = payload.and_then(|payload| payload.niche(self.db)).map(|niche| niche.bits);
        match payload.filter(|_| self.number_read(address, tag.bytes()) != niche) {
            Some(payload) => format!(".some({})", self.value_format(payload, address)),
            None => ".none".to_owned(),
        }
    }

    /// Whether a value of the type fits at the address: a pointer past an array's end points to none.
    fn value_fits(&self, written: Type, address: ValueAddress) -> bool {
        let size = type_layout(self.db, written).size;
        address.offset + size <= self.value.objects()[address.object as usize].bytes.len() as u64
    }

    fn struct_format(&self, written: Type, offsets: &[u64], address: ValueAddress) -> String {
        let name = type_name(self.db, written);
        let Members::Fields(fields) = members_of(self.db, written) else { return name };
        if fields.is_empty() {
            return format!("{name}.{{}}");
        }
        let mut shown = Vec::with_capacity(fields.len());
        for (field, &offset) in fields.iter().zip(offsets) {
            let value = self.value_format(field.field_type, address.offset_by(offset));
            shown.push(format!("{} = {value}", name_text(self.db, field.name)));
        }
        format!("{name}.{{ {} }}", shown.join(", "))
    }

    fn union_format(&self, written: Type, tag: Scalar, payload_offset: u64, address: ValueAddress) -> String {
        let Members::Variants(variants) = members_of(self.db, written) else { return type_name(self.db, written) };
        let number = self.number_read(address, tag.bytes());
        let Some(variant) = number.and_then(|number| variants.get(number as usize)) else {
            return "unwritten".to_owned();
        };
        let name = name_text(self.db, variant.name);
        match variant.payload {
            Some(payload) => format!(".{name}({})", self.value_format(payload, address.offset_by(payload_offset))),
            None => format!(".{name}"),
        }
    }

    fn storage_format(&self, written: Type, address: ValueAddress) -> String {
        let TypeKey::Storage { element, count } = *written.key(self.db) else {
            panic!("only a storage has the layout of one");
        };
        let count = count.as_value(self.db).unwrap_or(0);
        // A packed storage has eight elements in a byte.
        if element.as_scalar() == Some(Scalar::B1) {
            return format!("{count} bits");
        }
        let size = type_layout(self.db, element).size;
        let mut shown: Vec<String> = (0..count.min(ELEMENTS_MAX))
            .map(|index| self.value_format(element, address.offset_by(index * size)))
            .collect();
        if count > ELEMENTS_MAX {
            shown.push(format!("... {count}"));
        }
        format!(".{{ {} }}", shown.join(", "))
    }

    /// A `String`'s text in quotes, `None` for any other type.
    fn string_format(&self, written: Type, address: ValueAddress) -> Option<String> {
        let (declaration, _) = written.as_declared(self.db)?;
        if queries::language_item(self.db, "string") != Some(declaration) {
            return None;
        }
        // `start` and `count`, R-104.
        let target = queries::target(self.db);
        let count_size = count_type(self.db).as_scalar()?.bytes();
        let count = self.number_read(address.offset_by(u64::from(target.pointer_bytes())), count_size)? as u64;
        let Some(start) = self.pointer_read(address).filter(|_| count > 0) else { return Some("\"\"".to_owned()) };
        let bytes = &self.value.objects()[start.object as usize].bytes;
        let bytes = bytes.get(start.target as usize..(start.target + count.min(ELEMENTS_MAX)) as usize)?;
        let text = String::from_utf8_lossy(bytes);
        let rest = if count > ELEMENTS_MAX { format!("... {count}") } else { String::new() };
        Some(format!("{text:?}{rest}"))
    }
}
