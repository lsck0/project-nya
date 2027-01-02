//! The interning of a constant's final value, R-290. In: the value an evaluation gave, and its type. Out: the value a
//! constant keeps, or the cause and the path of the first part no constant keeps.
//!
//! 1. `parts_check` visits every part of the value by its type. It refuses a `*mut` and a pointer to nothing, and
//!    lists the floats it meets.
//! 2. `Value::floats_canonicalize` turns each NaN among those into the canonical one, R-289.
//!
//! The parts that wait are kept on the heap, so a value of any depth uses no thread stack.

use std::collections::BTreeMap;

use harness::intern::NameId;

use super::memory::{Object, Pointer, Value, scalar_read};
use super::{Cause, type_reaches};
use crate::check::{Db, FieldSignature, Members, Type, TypeKey, VariantSignature, members_of};
use crate::database::{Declaration, language_item, name_intern, name_text};
use crate::lang::{Lanes, Scalar};
use crate::layout::{LayoutKind, type_layout};

/// A part of a path into a value: `.next` a field or a variant, `[3]` an element, `.*` what a pointer points to.
#[derive(Clone, Copy)]
enum PathPart {
    Name(NameId),
    /// By its index, which the byte budget of an evaluation keeps far below 2 to the 32.
    Element(u32),
    Pointee,
}

/// A step of a path: the step before it, and the part it adds to that one's path.
struct PathStep {
    parent: u32,
    part: PathPart,
}

const _: () = assert!(size_of::<PathStep>() == 12);

/// The parent of a first step, and the step of the value itself.
const PATH_STEP_NONE: u32 = u32::MAX;

/// A place of the value that waits to be visited as a type.
#[derive(Clone, Copy)]
struct WaitingPlace {
    written: Type,
    object: u32,
    /// A pointer may lie outside its storage, R-327, so an offset wraps, and what it leads to there is found nowhere.
    offset: u64,
    path_step: u32,
}

const _: () = assert!(size_of::<WaitingPlace>() == 24);

/// Floats of one type side by side.
struct FloatRun {
    object: u32,
    offset: u64,
    scalar: Scalar,
    count: u64,
}

const _: () = assert!(size_of::<FloatRun>() == 24);

/// A constant's final value as it is interned, or the cause and the path of the first part no constant keeps.
pub fn value_intern(db: Db<'_>, written: Type, mut value: Value) -> Result<Value, Cause> {
    // An integer or a boolean is what it is.
    if written.as_scalar().is_some_and(|scalar| !scalar.is_float()) {
        return Ok(value);
    }
    let float_runs = parts_check(db, written, &value)?;
    for run in float_runs {
        value.floats_canonicalize(run.object, run.offset, run.scalar, run.count);
    }
    Ok(value)
}

/// Checks each part of a value from its first byte on and gives its floats.
fn parts_check(db: Db<'_>, written: Type, value: &Value) -> Result<Vec<FloatRun>, Cause> {
    let mut check = PartsCheck {
        db,
        value,
        slice: language_item(db, "slice"),
        visited: BTreeMap::new(),
        path_steps: Vec::new(),
        waiting: vec![WaitingPlace { written, object: 0, offset: 0, path_step: PATH_STEP_NONE }],
        float_runs: Vec::new(),
    };
    while let Some(place) = check.waiting.pop() {
        if check.visited_add(place) {
            check.place_visit(place)?;
        }
    }
    Ok(check.float_runs)
}

struct PartsCheck<'value> {
    db: Db<'value>,
    value: &'value Value,
    /// The declaration of `@lang(.slice)`.
    slice: Option<Declaration>,
    /// The types each object and offset was visited as.
    visited: BTreeMap<(u32, u64), Vec<Type>>,
    path_steps: Vec<PathStep>,
    /// A stack, so that what is pushed last is visited first.
    waiting: Vec<WaitingPlace>,
    float_runs: Vec<FloatRun>,
}

impl PartsCheck<'_> {
    /// Counts a place as visited with its type, once however many pointers or fields without bytes lead to it. Whether
    /// it was not yet.
    fn visited_add(&mut self, place: WaitingPlace) -> bool {
        if place.written.as_scalar().is_some() {
            return true;
        }
        let types = self.visited.entry((place.object, place.offset)).or_default();
        if types.contains(&place.written) {
            return false;
        }
        types.push(place.written);
        true
    }

    fn place_visit(&mut self, place: WaitingPlace) -> Result<(), Cause> {
        match *place.written.key(self.db) {
            TypeKey::Scalar(scalar) => self.scalars_visit(place, scalar, 1),
            TypeKey::Lanes(lanes) => self.scalars_visit(place, lanes.lane, lane_count(lanes)),
            TypeKey::Pointer { mutable: true, .. } => return Err(Cause::Writable(self.path_text(place.path_step))),
            TypeKey::Pointer { pointee, .. } => self.pointer_visit(place, pointee)?,
            TypeKey::Storage { element, .. } => self.storage_visit(place, element),
            TypeKey::Function { .. } => self.function_visit(place)?,
            TypeKey::Named(_)
            | TypeKey::Instance { .. }
            | TypeKey::Tuple(_)
            | TypeKey::Union(_)
            | TypeKey::KnownFunction(_) => self.declared_visit(place)?,
            _ => {}
        }
        Ok(())
    }

    fn scalars_visit(&mut self, place: WaitingPlace, scalar: Scalar, count: u64) {
        if !scalar.is_float() {
            return;
        }
        // The fields and elements of one type often stand side by side.
        if let Some(run) = self.float_runs.last_mut() {
            let run_end = run.offset.wrapping_add(run.count * u64::from(scalar.bytes()));
            if run.object == place.object && run.scalar == scalar && run_end == place.offset {
                run.count += count;
                return;
            }
        }
        self.float_runs.push(FloatRun { object: place.object, offset: place.offset, scalar, count });
    }

    fn pointer_visit(&mut self, place: WaitingPlace, pointee: Type) -> Result<(), Cause> {
        let Some(pointer) = self.pointer_find(place) else { return Ok(()) };
        self.pointee_exists_check(pointer, pointee, place.path_step)?;
        let path_step = self.path_step_add(place.path_step, PathPart::Pointee);
        self.waiting.push(WaitingPlace { written: pointee, object: pointer.object, offset: pointer.target, path_step });
        Ok(())
    }

    fn pointer_find(&self, place: WaitingPlace) -> Option<Pointer> {
        let pointers = &self.object(place).pointers;
        let index = pointers.binary_search_by_key(&place.offset, |pointer| pointer.offset).ok()?;
        Some(pointers[index])
    }

    /// Fails for a pointer to nothing, storage that ended or a `meta.dangling`, unless its pointee has no bytes.
    fn pointee_exists_check(&self, pointer: Pointer, pointee: Type, path_step: u32) -> Result<(), Cause> {
        let target = &self.value.objects()[pointer.object as usize];
        let is_nothing = target.bytes.is_empty() && target.function.is_none();
        if is_nothing && type_layout(self.db, pointee).size > 0 {
            return Err(Cause::Dangling(Some(self.path_text(path_step))));
        }
        Ok(())
    }

    /// Lets wait the environment of a function value, which is what its code's literal captures, R-053. A function that
    /// captures nothing has none; one of a literal ends with the call that made it.
    fn function_visit(&mut self, place: WaitingPlace) -> Result<(), Cause> {
        let Some(code) = self.pointer_find(place) else { return Ok(()) };
        let environment_place = WaitingPlace { offset: place.offset.wrapping_add(u64::from(code.bytes)), ..place };
        let Some(environment) = self.pointer_find(environment_place) else { return Ok(()) };
        let Some(literal) = self.value.objects()[code.object as usize].function else { return Ok(()) };
        let captured = Type::known_function(self.db, literal);
        self.pointee_exists_check(environment, captured, place.path_step)?;
        self.waiting.push(WaitingPlace {
            written: captured,
            object: environment.object,
            offset: environment.target,
            path_step: place.path_step,
        });
        Ok(())
    }

    fn storage_visit(&mut self, place: WaitingPlace, element: Type) {
        let element_size = type_layout(self.db, element).size;
        // An array whose elements have no bytes holds nothing.
        if let Some(count) = type_layout(self.db, place.written).size.checked_div(element_size) {
            self.elements_visit(place, element, count);
        }
    }

    /// Queues the elements side by side from a place on.
    fn elements_visit(&mut self, first: WaitingPlace, element: Type, count: u64) {
        // Elements that hold neither a pointer nor a float, a file's bytes, are not visited one by one.
        if !type_reaches(self.db, element, is_pointer_or_float) {
            return;
        }
        if let Some(scalar) = element.as_scalar() {
            return self.scalars_visit(first, scalar, count);
        }
        let element_size = type_layout(self.db, element).size;
        for index in (0..count).rev() {
            self.part_queue(first, PathPart::Element(index as u32), element, index * element_size);
        }
    }

    /// Queues the fields of a struct or an environment, the parts of a tuple, the elements of a slice or the payload of a
    /// union.
    fn declared_visit(&mut self, place: WaitingPlace) -> Result<(), Cause> {
        let layout = type_layout(self.db, place.written);
        match members_of(self.db, place.written) {
            Members::Fields(fields) => {
                let LayoutKind::Struct { offsets } = &layout.kind else { return Ok(()) };
                if self.is_slice(place.written) {
                    return self.slice_visit(place, &fields, offsets);
                }
                let placed = fields.iter().zip(offsets).filter(|(field, _)| field.has_room());
                for (field, &offset) in placed.rev() {
                    self.part_queue(place, PathPart::Name(field.name), field.field_type, offset);
                }
            }
            Members::Variants(variants) => match &layout.kind {
                LayoutKind::Union { tag, payload_offset } => {
                    self.union_visit(place, &variants, *tag, *payload_offset);
                }
                LayoutKind::Pointer => self.optional_pointer_visit(place, &variants),
                LayoutKind::Niche { tag } => self.optional_niche_visit(place, &variants, *tag),
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn is_slice(&self, written: Type) -> bool {
        written.as_declared(self.db).is_some_and(|(declaration, _)| Some(declaration) == self.slice)
    }

    /// The `count` of a slice, zero where its storage does not hold one.
    fn slice_count(&self, slice: WaitingPlace, count_offset: u64, count: Type) -> u64 {
        let start = slice.offset.wrapping_add(count_offset) as usize;
        let end = start.wrapping_add(type_layout(self.db, count).size as usize);
        self.object(slice).bytes.get(start..end).map_or(0, |bytes| scalar_read(bytes) as u64)
    }

    /// Queues the elements of a `@lang(.slice)`, a start and a count. The start of an empty one may point to nothing,
    /// R-277.
    fn slice_visit(&mut self, place: WaitingPlace, fields: &[FieldSignature], offsets: &[u64]) -> Result<(), Cause> {
        let [start, count] = fields else { return Ok(()) };
        let &[start_offset, count_offset] = offsets else { return Ok(()) };
        let count = self.slice_count(place, count_offset, count.field_type);
        if count == 0 {
            return Ok(());
        }
        let start_place = WaitingPlace {
            written: start.field_type,
            object: place.object,
            offset: place.offset.wrapping_add(start_offset),
            path_step: self.path_step_add(place.path_step, PathPart::Name(start.name)),
        };
        let &TypeKey::Pointer { pointee, mutable: false } = start.field_type.key(self.db) else {
            self.waiting.push(start_place);
            return Ok(());
        };
        let Some(pointer) = self.pointer_find(start_place) else { return Ok(()) };
        self.pointee_exists_check(pointer, pointee, start_place.path_step)?;
        let element_size = type_layout(self.db, pointee).size;
        if element_size == 0 {
            return Ok(());
        }
        // A count past the storage, which no read may use, walks what is there.
        let bytes_left =
            (self.value.objects()[pointer.object as usize].bytes.len() as u64).saturating_sub(pointer.target);
        let first = WaitingPlace {
            written: pointee,
            object: pointer.object,
            offset: pointer.target,
            path_step: place.path_step,
        };
        self.elements_visit(first, pointee, count.min(bytes_left / element_size));
        Ok(())
    }

    /// Queues the payload of the variant the tag names, none where the tag is unwritten.
    fn union_visit(&mut self, place: WaitingPlace, variants: &[VariantSignature], tag: Scalar, payload_offset: u64) {
        let Some(variant_index) = self.tag_read(place, tag) else { return };
        let Some(variant) = variants.get(variant_index as usize) else { return };
        let Some(payload) = variant.payload else { return };
        self.part_queue(place, PathPart::Name(variant.name), payload, payload_offset);
    }

    /// The bits of the integer a place begins with, `None` where they are unwritten.
    fn tag_read(&self, place: WaitingPlace, tag: Scalar) -> Option<u128> {
        let object = self.object(place);
        let tag_start = place.offset as usize;
        let tag_end = tag_start.wrapping_add(tag.bytes() as usize);
        let tag_bytes = object.bytes.get(tag_start..tag_end)?;
        if !object.is_written(tag_start, tag_end) {
            return None;
        }
        Some(tag_bytes.iter().rev().fold(0, |bits, &byte| bits << 8 | u128::from(byte)))
    }

    /// Lets wait the pointer that a `?*T` is, none for the null address, R-254.
    fn optional_pointer_visit(&mut self, place: WaitingPlace, variants: &[VariantSignature]) {
        if self.pointer_find(place).is_some() {
            self.some_queue(place, variants);
        }
    }

    /// Queues the payload of a `?T` over a niche, none where its first bytes are the niche or unwritten, R-330.
    fn optional_niche_visit(&mut self, place: WaitingPlace, variants: &[VariantSignature], tag: Scalar) {
        let Some(payload) = place.written.optional_payload(self.db) else { return };
        let Some(niche) = payload.niche(self.db) else { return };
        let Some(bits) = self.tag_read(place, tag) else { return };
        if bits != niche.bits {
            self.some_queue(place, variants);
        }
    }

    /// Queues the payload of a `some` that has no tag, which lies where the `?T` does.
    fn some_queue(&mut self, place: WaitingPlace, variants: &[VariantSignature]) {
        for variant in variants {
            if let Some(payload) = variant.payload {
                self.part_queue(place, PathPart::Name(variant.name), payload, 0);
            }
        }
    }

    fn object(&self, place: WaitingPlace) -> &Object {
        &self.value.objects()[place.object as usize]
    }

    /// Queues a part of a place, `offset` bytes into it.
    fn part_queue(&mut self, whole: WaitingPlace, part: PathPart, written: Type, offset: u64) {
        let path_step = self.path_step_add(whole.path_step, part);
        self.waiting.push(WaitingPlace {
            written,
            object: whole.object,
            offset: whole.offset.wrapping_add(offset),
            path_step,
        });
    }

    fn path_step_add(&mut self, parent: u32, part: PathPart) -> u32 {
        self.path_steps.push(PathStep { parent, part });
        self.path_steps.len() as u32 - 1
    }

    /// The path that leads to a step, `.node.next[3]`.
    fn path_text(&self, mut path_step: u32) -> NameId {
        let mut parts = Vec::new();
        while path_step != PATH_STEP_NONE {
            let last = &self.path_steps[path_step as usize];
            parts.push(last.part);
            path_step = last.parent;
        }
        let mut path = String::new();
        for part in parts.into_iter().rev() {
            match part {
                PathPart::Name(name) => path.extend([".", name_text(self.db, name)]),
                PathPart::Element(index) => path.push_str(&format!("[{index}]")),
                PathPart::Pointee => path.push_str(".*"),
            }
        }
        name_intern(self.db, &path)
    }
}

/// How many lanes a vector or a matrix has.
fn lane_count(lanes: Lanes) -> u64 {
    u64::from(lanes.bytes() / lanes.lane.bytes()) * u64::from(lanes.columns)
}

/// Whether interning looks at a value of this type itself, not only at its parts.
fn is_pointer_or_float(key: &TypeKey) -> bool {
    match key {
        TypeKey::Pointer { .. } | TypeKey::Function { .. } => true,
        TypeKey::Scalar(scalar) => scalar.is_float(),
        TypeKey::Lanes(lanes) => lanes.lane.is_float(),
        _ => false,
    }
}
