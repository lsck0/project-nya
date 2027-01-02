//! What `std/meta` tells of a program, as constants whose values the compiler writes and no body gives: `type_info(T)`,
//! which describes a type, R-225, and `tagged(Tag)`, which holds the declarations with a tag, R-175. Each is an instance
//! over its argument, so a program holds it once. In: the type. Out: its value as flat rows, where another type's
//! description and a tag's value are references to their own constants.
//!
//! 1. `ReflectedTypes::find` and `TaggedRow::find` read the structs of `std/meta` that the rows are of.
//! 2. `MemberRows::read` lists the fields, variants or values of a type, each with its place, and `named_marks` and
//!    `named_tags` what stands before the type and before each of them. `tagged_declarations` lists the program's
//!    declarations with a tag, by stable symbol.
//! 3. `ValueWriter` writes the rows of each kind into one object, and every name into one text.

use std::collections::BTreeMap;

use harness::intern::NameId;

use crate::check::{
    Db, Members, NamedMark, NamedTag, Type, TypeKey, declaration_tags, function_symbol, has_every_parameter,
    members_of, meta_type_find, named_marks, named_tags, prelude, scopes_all, type_symbol,
};
use crate::database::{self as queries, Declaration, Instance, instance_index, name_intern, name_text};
use crate::interpret::{Object, Pointer, Value};
use crate::lang::{Lanes, Scalar};
use crate::layout::{LayoutKind, TypeLayout, type_layout};

/// The name of the constant that describes a type, which no name in the source finds and a message shows.
pub(crate) const TYPE_INFO_NAME: &str = "type_info(...)";

/// The name of the constant that holds the declarations with a tag.
pub(crate) const TAGGED_NAME: &str = "tagged(...)";

/// The constant that describes a type, held by `meta.TypeInfo`, its type; `None` where `std/meta` declares none.
pub(crate) fn type_info_constant(db: Db<'_>, described: Type) -> Option<Instance> {
    let declaration = written_constant(db, meta_type_find(db, "TypeInfo")?, TYPE_INFO_NAME);
    Some(Instance::new(db, declaration, vec![described]))
}

/// The constant that holds the declarations with a tag of type `tag`, held by `meta.Tagged`.
pub(crate) fn tagged_constant(db: Db<'_>, tag: Type) -> Option<Instance> {
    let declaration = written_constant(db, meta_type_find(db, "Tagged")?, TAGGED_NAME);
    Some(Instance::new(db, declaration, vec![tag]))
}

/// A constant without a place in the source, whose holder is a struct of `std/meta`.
fn written_constant(db: Db<'_>, holder: Declaration, name: &str) -> Declaration {
    Declaration::new(db, holder.file(db), Some(holder), name_intern(db, name), 0, 0)
}

// ---------------------------------------------------------------------------------------------- the structs of std/meta

/// A struct of `std/meta` whose values the compiler writes: its size and the offset of each of its fields.
struct Row<const FIELDS: usize> {
    size: u64,
    offsets: [u64; FIELDS],
    types: [Type; FIELDS],
}

impl<const FIELDS: usize> Row<FIELDS> {
    /// The struct `written` where it declares these fields in this order, `None` for any other type.
    fn read(db: Db<'_>, written: Type, names: [&str; FIELDS]) -> Option<Self> {
        let Members::Fields(fields) = members_of(db, written) else { return None };
        let layout = type_layout(db, written);
        let LayoutKind::Struct { offsets } = &layout.kind else { return None };
        let are_named = fields.iter().map(|field| name_text(db, field.name)).eq(names);
        are_named.then(|| Self {
            size: layout.size,
            offsets: std::array::from_fn(|index| offsets[index]),
            types: std::array::from_fn(|index| fields[index].field_type),
        })
    }
}

/// What `meta.type_info` gives and the rows its lists are of, R-225 and R-072.
pub(crate) struct ReflectedTypes {
    info: Row<8>,
    field: Row<5>,
    variant: Row<4>,
    mark: Row<1>,
    any: Row<2>,
}

impl ReflectedTypes {
    /// The structs as `std/meta` declares them, `None` where one differs from its row in COMPILER_SPEC, Intrinsics.
    pub(crate) fn find(db: Db<'_>) -> Option<Self> {
        let info_type = Type::named(db, meta_type_find(db, "TypeInfo")?);
        let info_names = ["name", "size", "alignment", "marks", "tags", "fields", "variants", "element"];
        let info = Row::read(db, info_type, info_names)?;
        let [name, size, alignment, marks, tags, fields, variants, element] = info.types;
        let [mark_type, any_type] = [list_item(db, marks)?, list_item(db, tags)?];
        let [field_type, variant_type] = [list_item(db, fields)?, list_item(db, variants)?];
        let found = Self {
            field: Row::read(db, field_type, ["name", "type_info", "offset", "marks", "tags"])?,
            variant: Row::read(db, variant_type, ["name", "type_info", "marks", "tags"])?,
            mark: Row::read(db, mark_type, ["name"])?,
            any: Row::read(db, any_type, ["pointer", "type_info"])?,
            info,
        };
        let word = Type::scalar(Scalar::U64);
        let byte = Type::scalar(Scalar::U8);
        let info_pointer = info_type.pointer_to(db, false);
        let optional = Type::declared(db, queries::language_item(db, "option")?, &[info_pointer]);
        let are_typed = [size, alignment, element] == [word, word, optional]
            && found.field.types == [name, info_pointer, word, marks, tags]
            && found.variant.types == [name, optional, marks, tags]
            && found.mark.types == [name]
            && found.any.types == [byte.pointer_to(db, false), info_pointer]
            && name == Type::named(db, queries::language_item(db, "string")?);
        are_typed.then_some(found)
    }
}

/// The type of the items of a `Slice(*T)`.
fn list_item(db: Db<'_>, list: Type) -> Option<Type> {
    let (declaration, arguments) = list.as_declared(db)?;
    if queries::language_item(db, "slice") != Some(declaration) {
        return None;
    }
    let item_pointer = arguments.types(db).next()?;
    Some(item_pointer.pointee(db)?.0)
}

// ------------------------------------------------------------------------------------------------- the described type

/// A field, a variant or a value of a type. `member_type` is `None` for one that carries nothing.
struct MemberRow {
    name: NameId,
    member_type: Option<Type>,
    offset: u64,
}

const _: () = assert!(size_of::<MemberRow>() == 24);

/// The members of a type, an enum's values among the variants.
#[derive(Default)]
struct MemberRows {
    fields: Vec<MemberRow>,
    variants: Vec<MemberRow>,
}

impl MemberRows {
    fn read(db: Db<'_>, described: Type, layout: &TypeLayout) -> Self {
        // The members of a C union all lie at its start.
        let offset_of = |index: usize| {
            if let LayoutKind::Struct { offsets } = &layout.kind { offsets[index] } else { 0 }
        };
        match members_of(db, described) {
            Members::Fields(fields) | Members::Overlaid(fields) => {
                let rows = fields.iter().enumerate().map(|(index, field)| MemberRow {
                    name: field.name,
                    member_type: Some(field.field_type),
                    offset: offset_of(index),
                });
                Self { fields: rows.collect(), ..Self::default() }
            }
            Members::Variants(variants) => {
                let rows = variants.iter().map(|variant| MemberRow {
                    name: variant.name,
                    member_type: variant.payload,
                    offset: 0,
                });
                Self { variants: rows.collect(), ..Self::default() }
            }
            Members::Values(signature) => {
                let rows =
                    signature.values.iter().map(|value| MemberRow { name: value.name, member_type: None, offset: 0 });
                Self { variants: rows.collect(), ..Self::default() }
            }
            Members::Error | Members::None => Self::default(),
        }
    }
}

/// The type of the elements of an array, a slice, a vector, the columns of a matrix among them, or a pointer.
fn element_type(db: Db<'_>, described: Type) -> Option<Type> {
    if let Some((pointee, _)) = described.pointee(db) {
        return Some(pointee);
    }
    if let Some(lanes) = described.as_lanes(db) {
        let is_matrix = lanes.columns > 1;
        return Some(if is_matrix { Type::lanes(db, Lanes { columns: 1, ..lanes }) } else { Type::scalar(lanes.lane) });
    }
    list_item(db, described).or_else(|| storage_element(db, described)).or_else(|| array_element(db, described))
}

fn storage_element(db: Db<'_>, described: Type) -> Option<Type> {
    let TypeKey::Storage { element, .. } = *described.key(db) else { return None };
    Some(element)
}

/// The type of the elements of a type of the prelude that is a storage and nothing else, `T[n]`.
fn array_element(db: Db<'_>, described: Type) -> Option<Type> {
    let (declaration, _) = described.as_declared(db)?;
    let Members::Fields(fields) = members_of(db, described) else { return None };
    let [storage] = fields.as_slice() else { return None };
    if prelude(db) != Some(declaration.file(db)) {
        return None;
    }
    storage_element(db, storage.field_type)
}

// ------------------------------------------------------------------------------------------------------------ the value

/// The objects of a description: the description itself, one without bytes that an empty list starts at, every name,
/// and the rows of each kind. What they refer to follows.
const INFO: u32 = 0;
const EMPTY: u32 = 1;
const TEXT: u32 = 2;
const MEMBERS: u32 = 3;
const MARKS: u32 = 4;
const TAGS: u32 = 5;
const OBJECTS: usize = 6;

/// The value of the constant that describes a type, `None` where the type has no size, which its own error says, or
/// where `std/meta` declares other structs.
pub(crate) fn type_info_value(db: Db<'_>, described: Type) -> Option<Value> {
    let types = ReflectedTypes::find(db)?;
    let layout = type_layout(db, described);
    if matches!(layout.kind, LayoutKind::Cyclic | LayoutKind::TooLarge) {
        return None;
    }
    let rows = MemberRows::read(db, described, &layout);
    let declaration = described.as_declared(db).map(|(declaration, _)| declaration);
    let members: Vec<NameId> = rows.fields.iter().chain(&rows.variants).map(|member| member.name).collect();
    let marks = declaration.map_or_else(Vec::new, |declaration| named_marks(db, declaration));
    let tags = declaration.map_or_else(Vec::new, |declaration| named_tags(db, declaration, &members));
    let mut writer = ValueWriter::new(
        db,
        [
            types.info.size,
            rows.fields.len() as u64 * types.field.size + rows.variants.len() as u64 * types.variant.size,
            marks.len() as u64 * types.mark.size,
            tags.len() as u64 * types.any.size,
        ],
    );
    writer.marks_write(&types, &marks);
    writer.tags_write(&types, &tags)?;

    let mut annotations = Annotations { types: &types, marks: &marks, tags: &tags, marks_read: 0, tags_read: 0 };
    let [name, size, alignment, marks_at, tags_at, fields, variants, element] = types.info.slots(INFO, 0);
    writer.text_write(name, &type_symbol(db, described));
    writer.word_write(size, layout.size);
    writer.word_write(alignment, u64::from(layout.align));
    writer.annotations_write([marks_at, tags_at], annotations.of_next(None));
    writer.run_write(fields, types.field.run(MEMBERS, 0, rows.fields.len()));
    writer.run_write(variants, types.variant.run(MEMBERS, 0, rows.variants.len()));
    writer.type_info_write(element, element_type(db, described))?;

    for (index, field) in rows.fields.iter().enumerate() {
        let [name, type_info, offset, marks_at, tags_at] = types.field.slots(MEMBERS, index);
        writer.text_write(name, name_text(db, field.name));
        writer.type_info_write(type_info, field.member_type)?;
        writer.word_write(offset, field.offset);
        writer.annotations_write([marks_at, tags_at], annotations.of_next(Some(field.name)));
    }
    for (index, variant) in rows.variants.iter().enumerate() {
        let [name, type_info, marks_at, tags_at] = types.variant.slots(MEMBERS, index);
        writer.text_write(name, name_text(db, variant.name));
        writer.type_info_write(type_info, variant.member_type)?;
        writer.annotations_write([marks_at, tags_at], annotations.of_next(Some(variant.name)));
    }
    Some(writer.value())
}

/// Where a field of a row stands: `offset` bytes into an object.
#[derive(Clone, Copy)]
struct Slot {
    object: u32,
    offset: u64,
}

/// `count` rows side by side, or bytes, from `start` bytes into an object on.
#[derive(Clone, Copy)]
struct Run {
    object: u32,
    start: u64,
    count: usize,
}

impl<const FIELDS: usize> Row<FIELDS> {
    /// Where the fields of the `index`th row of an object stand.
    fn slots(&self, object: u32, index: usize) -> [Slot; FIELDS] {
        self.offsets.map(|offset| Slot { object, offset: index as u64 * self.size + offset })
    }

    fn run(&self, object: u32, index: usize, count: usize) -> Run {
        Run { object, start: index as u64 * self.size, count }
    }
}

/// The marks and the tags of a type's declaration, its own and then each member's, and how many were given out.
struct Annotations<'rows> {
    types: &'rows ReflectedTypes,
    marks: &'rows [NamedMark],
    tags: &'rows [NamedTag],
    marks_read: usize,
    tags_read: usize,
}

impl Annotations<'_> {
    /// The marks and the tags before the next member, `None` for the declaration itself.
    fn of_next(&mut self, member: Option<NameId>) -> [Run; 2] {
        let marks = self.marks[self.marks_read..].iter().take_while(|mark| mark.member == member).count();
        let tags = self.tags[self.tags_read..].iter().take_while(|tag| tag.member == member).count();
        let runs = [self.types.mark.run(MARKS, self.marks_read, marks), self.types.any.run(TAGS, self.tags_read, tags)];
        self.marks_read += marks;
        self.tags_read += tags;
        runs
    }
}

/// Writes a description's objects as the program's target lays them out. `text` holds every name, one after another,
/// and `references` the object that stands for each constant referred to, by its instance's index.
struct ValueWriter<'written> {
    db: Db<'written>,
    objects: Vec<Object>,
    text: Vec<u8>,
    references: BTreeMap<u32, u32>,
    pointer_bytes: u32,
}

impl<'written> ValueWriter<'written> {
    /// A writer whose description, members, marks and tags take these many bytes.
    fn new(db: Db<'written>, [info, members, marks, tags]: [u64; 4]) -> Self {
        let mut objects = Vec::with_capacity(2 * OBJECTS);
        objects.extend([info, 0, 0, members, marks, tags].map(|size| Object::unwritten(size as usize)));
        let pointer_bytes = queries::target(db).pointer_bytes();
        Self { db, objects, text: Vec::new(), references: BTreeMap::new(), pointer_bytes }
    }

    fn value(mut self) -> Value {
        self.objects[TEXT as usize] = Object::written(self.text);
        Value::new(self.objects)
    }

    fn bytes_write(&mut self, slot: Slot, bytes: &[u8]) {
        let (start, end) = (slot.offset as usize, slot.offset as usize + bytes.len());
        let object = &mut self.objects[slot.object as usize];
        object.bytes[start..end].copy_from_slice(bytes);
        object.mark(start, end, true);
    }

    fn word_write(&mut self, slot: Slot, word: u64) {
        self.bytes_write(slot, &word.to_le_bytes());
    }

    /// A number as wide as a pointer.
    fn count_write(&mut self, slot: Slot, count: u64) {
        self.bytes_write(slot, &count.to_le_bytes()[..self.pointer_bytes as usize]);
    }

    fn pointer_write(&mut self, slot: Slot, to: Slot) {
        self.count_write(slot, 0);
        let pointer = Pointer { offset: slot.offset, target: to.offset, object: to.object, bytes: self.pointer_bytes };
        self.objects[slot.object as usize].pointers.push(pointer);
    }

    /// A start and the count after it, which a `String` and a `Slice` are, R-107, R-277.
    fn run_write(&mut self, slot: Slot, run: Run) {
        let start = Slot { object: run.object, offset: run.start };
        self.pointer_write(slot, if run.count == 0 { Slot { object: EMPTY, offset: 0 } } else { start });
        let count = Slot { offset: slot.offset + u64::from(self.pointer_bytes), ..slot };
        self.count_write(count, run.count as u64);
    }

    fn text_write(&mut self, slot: Slot, text: &str) {
        let start = self.text.len() as u64;
        self.text.extend_from_slice(text.as_bytes());
        self.run_write(slot, Run { object: TEXT, start, count: text.len() });
    }

    fn annotations_write(&mut self, [marks_at, tags_at]: [Slot; 2], [marks, tags]: [Run; 2]) {
        self.run_write(marks_at, marks);
        self.run_write(tags_at, tags);
    }

    /// The address of another constant, which the value refers to and does not hold.
    fn reference_write(&mut self, slot: Slot, constant: Instance) {
        let next = u32::try_from(self.objects.len()).expect("a type names under 2^32 others");
        let to = *self.references.entry(instance_index(constant)).or_insert(next);
        if to == next {
            self.objects.push(Object { function: Some(constant), ..Object::default() });
        }
        self.pointer_write(slot, Slot { object: to, offset: 0 });
    }

    /// The address of a type's description, null for no type. `None` where `std/meta` declares no `TypeInfo`.
    fn type_info_write(&mut self, slot: Slot, described: Option<Type>) -> Option<()> {
        match described {
            Some(described) => self.reference_write(slot, type_info_constant(self.db, described)?),
            None => self.count_write(slot, 0),
        }
        Some(())
    }

    fn marks_write(&mut self, types: &ReflectedTypes, marks: &[NamedMark]) {
        for (index, mark) in marks.iter().enumerate() {
            let [name] = types.mark.slots(MARKS, index);
            self.text_write(name, &mark.name);
        }
    }

    /// Each tag as the `meta.Any` of the constant that holds its value, R-073.
    fn tags_write(&mut self, types: &ReflectedTypes, tags: &[NamedTag]) -> Option<()> {
        for (index, tag) in tags.iter().enumerate() {
            let [pointer, type_info] = types.any.slots(TAGS, index);
            self.reference_write(pointer, Instance::of(self.db, tag.declaration));
            self.type_info_write(type_info, Some(tag.written))?;
        }
        Some(())
    }
}

// -------------------------------------------------------------------------------------------- the tagged declarations

/// `Slice(*meta.Tagged(tag))`, the type of `meta.tagged(tag)`.
pub(crate) fn tagged_type(db: Db<'_>, tag: Type) -> Option<Type> {
    let entry = Type::declared(db, meta_type_find(db, "Tagged")?, &[tag]);
    Some(Type::declared(db, queries::language_item(db, "slice")?, &[entry.pointer_to(db, false)]))
}

/// An entry of `meta.tagged(tag)`, its `target` a `meta.Declaration`, which holds its stable symbol.
struct TaggedRow {
    entry: Row<2>,
    target: Row<1>,
}

impl TaggedRow {
    fn find(db: Db<'_>, tag: Type) -> Option<Self> {
        let declaration = Type::named(db, meta_type_find(db, "Declaration")?);
        let entry = Type::declared(db, meta_type_find(db, "Tagged")?, &[tag]);
        let found =
            Self { entry: Row::read(db, entry, ["target", "tag"])?, target: Row::read(db, declaration, ["symbol"])? };
        let are_typed = found.entry.types == [declaration, tag.pointer_to(db, false)]
            && found.target.types == [Type::named(db, queries::language_item(db, "string")?)];
        are_typed.then_some(found)
    }
}

/// Whether `std/meta` declares what `meta.tagged` gives as its row in COMPILER_SPEC, Intrinsics, does.
pub(crate) fn is_tagged_declared(db: Db<'_>) -> bool {
    let declaration = meta_type_find(db, "Declaration").map(|declaration| Type::named(db, declaration));
    declaration.is_some_and(|some_type| TaggedRow::find(db, some_type).is_some())
}

/// A tag of the wanted type, and the stable symbol of the declaration it stands before.
struct TaggedDeclaration {
    symbol: String,
    tag: Declaration,
}

const _: () = assert!(size_of::<TaggedDeclaration>() == 32);

/// Every declaration of the program with a tag of type `tag`, by stable symbol, R-175. Those of one symbol, as each
/// `const _` of a file is, stay in the order they stand in.
fn tagged_declarations(db: Db<'_>, tag: Type) -> Vec<TaggedDeclaration> {
    let mut found = Vec::new();
    for &file in scopes_all(db).iter().filter(|&&file| has_every_parameter(db, file)) {
        for &target in queries::scope_tagged(db, file).iter() {
            let is_wanted = |&own: &Declaration| queries::declaration_signature(db, own).constant() == Some(tag);
            let tags = declaration_tags(db, target).filter(is_wanted);
            found.extend(tags.map(|tag| TaggedDeclaration { symbol: function_symbol(db, target), tag }));
        }
    }
    found.sort_by(|left, right| left.symbol.cmp(&right.symbol));
    found
}

/// The value of `meta.tagged(tag)`, which refers to the constant of each tag. `None` where `std/meta` declares other
/// structs.
pub(crate) fn tagged_value(db: Db<'_>, tag: Type) -> Option<Value> {
    let row = TaggedRow::find(db, tag)?;
    let declarations = tagged_declarations(db, tag);
    harness::counter!("meta.tagged_declarations", declarations.len() as u64);
    let list = type_layout(db, tagged_type(db, tag)?);
    let mut writer = ValueWriter::new(db, [list.size, declarations.len() as u64 * row.entry.size, 0, 0]);
    writer.run_write(Slot { object: INFO, offset: 0 }, row.entry.run(MEMBERS, 0, declarations.len()));
    for (index, declaration) in declarations.iter().enumerate() {
        let [target, tag] = row.entry.slots(MEMBERS, index);
        let [symbol] = row.target.offsets;
        writer.text_write(Slot { offset: target.offset + symbol, ..target }, &declaration.symbol);
        writer.reference_write(tag, Instance::of(db, declaration.tag));
    }
    Some(writer.value())
}
