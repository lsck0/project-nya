//! A constant's value as read-only data, R-070, R-290. A value is its own bytes and the allocations it points into; its
//! data is blocks of bytes with relocations, the places that hold an address. `ConstantData::new` makes it:
//!
//! A value of bytes alone is one block of them. Any other takes three steps:
//!
//! 1. `DataWriter::new` finds each allocation's alignment and the functions the value points at. Where the value refers
//!    to other constants, `ConstantData::of_parts` puts the allocations of all of them side by side before.
//! 2. `objects_by_block` groups the allocations into blocks and orders those.
//! 3. `DataWriter::block_write` writes each block's bytes, then `pointer_write` each of its relocations.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::database::{Instance, instance_index};
use crate::interpret::{Evaluation, Object, Pointer, Value};

/// The alignment nothing asks more of, a page.
const ALIGN_LOG_MAX: u32 = 12;

/// The address, in a pointer of `pointer_bytes`, of an allocation without bytes, which nothing reads: not null, and
/// aligned for every type.
pub const fn empty_address(pointer_bytes: u32) -> u64 {
    1 << (4 * pointer_bytes)
}

/// What a relocation adds its addend to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataTarget {
    /// An earlier block.
    Block(u32),
    /// The block that holds the relocation.
    Itself,
    /// A function, an index of `ConstantData::functions`.
    Function(u32),
}

/// An address in a block: the zero bytes at `offset` that hold it, as many as the target's pointers take, and the
/// `addend` from its target's start. A pointer may lie outside its storage, R-327, so the addend may lead before its
/// target or past it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DataRelocation {
    pub offset: u32,
    pub addend: i64,
    pub target: DataTarget,
}

/// A block: a range of `ConstantData::bytes` and one of its relocations, those in the order of their offsets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DataBlock {
    pub align: u32,
    pub bytes: [u32; 2],
    pub relocations: [u32; 2],
}

const _: () = assert!(size_of::<DataRelocation>() == 24);
const _: () = assert!(size_of::<DataBlock>() == 20);
const _: () = assert!(size_of::<Placement>() == 12);

/// A constant's value as data, its own bytes `start` bytes into the last block: those of one that stands in a circle with
/// others lie where its symbol puts them, so that the circle is the same block whichever of them a function reads.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ConstantData {
    pub blocks: Vec<DataBlock>,
    pub bytes: Vec<u8>,
    pub relocations: Vec<DataRelocation>,
    /// The stable symbols of the functions it holds the addresses of, R-025.
    pub functions: Vec<String>,
    pub start: u32,
}

/// A constant by its stable symbol, R-025, and its value, for the data of one that refers to it, its type aligned to
/// `align`.
pub struct ConstantPart {
    pub constant: Instance,
    pub symbol: String,
    pub align: u32,
    pub evaluation: Arc<Evaluation>,
}

const _: () = assert!(size_of::<ConstantPart>() == 40);

impl ConstantPart {
    fn objects(&self) -> &[Object] {
        self.evaluation.outcome.as_ref().map_or(&[], Value::objects)
    }
}

impl ConstantData {
    /// The data of a value whose type is aligned to `align`, a function by the stable symbol `symbol` gives.
    pub fn new(value: &Value, align: u32, symbol: impl Fn(Instance) -> String) -> Self {
        if let [object] = value.objects()
            && object.pointers.is_empty()
            && object.function.is_none()
        {
            return Self::of_bytes(&object.bytes, align);
        }
        let mut aligns = vec![align];
        aligns.extend(value.objects().iter().skip(1).map(object_align));
        Self::of_objects(DataWriter::new(value.objects(), aligns, symbol), 0)
    }

    /// The data of the first of `parts`, which hold a value each and are all the constants that those refer to.
    pub fn of_parts<Symbol>(mut parts: Vec<ConstantPart>, symbol: Symbol) -> Self
    where
        Symbol: Fn(Instance) -> String,
    {
        let root = instance_index(parts[0].constant);
        parts.sort_by(|left, right| left.symbol.cmp(&right.symbol));
        let mut starts: BTreeMap<u32, u32> = BTreeMap::new();
        let mut count = 0;
        for part in &parts {
            let start = u32::try_from(count).expect("a constant's allocations are within its budget");
            starts.insert(instance_index(part.constant), start);
            count += part.objects().len();
        }
        let mut objects: Vec<Object> = Vec::with_capacity(count);
        let mut aligns: Vec<u32> = Vec::with_capacity(count);
        for part in &parts {
            let start = starts[&instance_index(part.constant)];
            let named = |object: &Object| starts.get(&instance_index(object.function?)).copied();
            for (index, object) in part.objects().iter().enumerate() {
                aligns.push(if index == 0 { part.align } else { object_align(object) });
                // Every pointer to it leads to the constant's own bytes instead.
                if named(object).is_some() {
                    objects.push(Object::default());
                    continue;
                }
                let mut object = object.clone();
                for pointer in &mut object.pointers {
                    pointer.object = named(&part.objects()[pointer.object as usize]).unwrap_or(start + pointer.object);
                }
                objects.push(object);
            }
        }
        Self::of_objects(DataWriter::new(&objects, aligns, symbol), starts[&root])
    }

    /// The data of the object `root` and of all it points into.
    fn of_objects(mut writer: DataWriter<'_>, root: u32) -> Self {
        let blocks = objects_by_block(writer.objects, root);
        let mut start = 0;
        for &end in &blocks.ends {
            writer.block_write(&blocks.members[start..end as usize]);
            start = end as usize;
        }
        writer.data.start = writer.placements[root as usize].offset;
        writer.data
    }

    fn of_bytes(bytes: &[u8], align: u32) -> Self {
        let block = DataBlock { align, bytes: [0, data_offset(bytes.len() as u64)], relocations: [0, 0] };
        Self { blocks: vec![block], bytes: bytes.to_vec(), ..Self::default() }
    }

    pub fn block_bytes(&self, block: &DataBlock) -> &[u8] {
        &self.bytes[block.bytes[0] as usize..block.bytes[1] as usize]
    }

    pub fn block_relocations(&self, block: &DataBlock) -> &[DataRelocation] {
        &self.relocations[block.relocations[0] as usize..block.relocations[1] as usize]
    }
}

/// Where an object of the value starts: `offset` bytes into `target`. An allocation without bytes has no `target` and
/// stands nowhere.
#[derive(Clone, Copy)]
struct Placement {
    target: Option<DataTarget>,
    offset: u32,
}

/// Writes a value's objects as blocks, those a block points into before it.
struct DataWriter<'value> {
    objects: &'value [Object],
    data: ConstantData,
    /// Each object's alignment and start, by its index; the start of one with bytes is known once its block is written.
    aligns: Vec<u32>,
    placements: Vec<Placement>,
}

impl<'value> DataWriter<'value> {
    fn new(objects: &'value [Object], aligns: Vec<u32>, symbol: impl Fn(Instance) -> String) -> Self {
        let mut data = ConstantData::default();
        let mut placements = Vec::with_capacity(objects.len());
        for object in objects {
            let mut target = (!object.bytes.is_empty()).then_some(DataTarget::Itself);
            if let Some(function) = object.function {
                let index = u32::try_from(data.functions.len()).expect("a program names under 2^32 functions");
                target = Some(DataTarget::Function(index));
                data.functions.push(symbol(function));
            }
            placements.push(Placement { target, offset: 0 });
        }
        Self { objects, data, aligns, placements }
    }

    /// One block of the objects `members`, side by side.
    fn block_write(&mut self, members: &[u32]) {
        let bytes_start = self.data.bytes.len();
        let relocations_start = self.data.relocations.len();
        for member in members.iter().map(|&member| member as usize) {
            let offset = (self.data.bytes.len() - bytes_start).next_multiple_of(self.aligns[member] as usize);
            self.data.bytes.resize(bytes_start + offset, 0);
            self.data.bytes.extend_from_slice(&self.objects[member].bytes);
            let offset = data_offset(offset as u64);
            self.placements[member] = Placement { target: Some(DataTarget::Itself), offset };
        }
        for member in members.iter().map(|&member| member as usize) {
            for pointer in &self.objects[member].pointers {
                self.pointer_write(bytes_start, self.placements[member].offset, pointer);
            }
        }
        let index = u32::try_from(self.data.blocks.len()).expect("a constant's blocks are within its budget");
        let block = Some(DataTarget::Block(index));
        self.data.blocks.push(DataBlock {
            align: members.iter().map(|&member| self.aligns[member as usize]).max().expect("a block holds an object"),
            bytes: [bytes_start as u32, data_offset(self.data.bytes.len() as u64)],
            relocations: [relocations_start as u32, self.data.relocations.len() as u32],
        });
        for &member in members {
            self.placements[member as usize].target = block;
        }
    }

    /// A pointer of the object at `object_offset` of the block whose bytes start at `bytes_start`.
    fn pointer_write(&mut self, bytes_start: usize, object_offset: u32, pointer: &Pointer) {
        let offset = object_offset + data_offset(pointer.offset);
        let placement = self.placements[pointer.object as usize];
        let Some(target) = placement.target else {
            let slot = bytes_start + offset as usize;
            let address = empty_address(pointer.bytes).wrapping_add(pointer.target);
            let size = pointer.bytes as usize;
            self.data.bytes[slot..slot + size].copy_from_slice(&address.to_le_bytes()[..size]);
            return;
        };
        // The offset wraps as an address does, so one before the storage is negative.
        let addend = i64::from(placement.offset).wrapping_add(pointer.target as i64);
        self.data.relocations.push(DataRelocation { offset, addend, target });
    }
}

/// The objects of each block, one block's after another's. `ends` says where the members of each block end.
struct ObjectBlocks {
    members: Vec<u32>,
    ends: Vec<u32>,
}

/// The objects of each block, a block after those it points into. An object with bytes is a block of its own, so equal
/// allocations of a program's constants are equal blocks; those that point into each other in a circle are one block, in
/// the order of `objects`.
fn objects_by_block(objects: &[Object], root: u32) -> ObjectBlocks {
    let mut search = BlockSearch {
        objects,
        visits: vec![Visit::Unseen; objects.len()],
        ungrouped: Vec::new(),
        circle_starts: Vec::new(),
        blocks: ObjectBlocks { members: Vec::with_capacity(objects.len()), ends: Vec::with_capacity(objects.len()) },
    };
    search.objects_follow(root);
    search.blocks
}

/// The search for the strongly connected objects along a path, Gabow's algorithm.
struct BlockSearch<'value> {
    objects: &'value [Object],
    visits: Vec<Visit>,
    /// The objects met whose block is not known yet, in the order they were met.
    ungrouped: Vec<u32>,
    /// The positions in `ungrouped` where what may still be a block begins.
    circle_starts: Vec<u32>,
    blocks: ObjectBlocks,
}

#[derive(Clone, Copy)]
enum Visit {
    Unseen,
    /// Met, and at this position of `ungrouped`.
    Ungrouped(u32),
    Grouped,
}

const _: () = assert!(size_of::<Visit>() == 8);

/// An object whose pointers are being followed.
struct Followed {
    object: u32,
    pointers_read: u32,
}

const _: () = assert!(size_of::<Followed>() == 8);

impl BlockSearch<'_> {
    /// Follows every pointer from `root` on, without recursion since a chain of them has any length.
    fn objects_follow(&mut self, root: u32) {
        let mut path = vec![self.object_open(root)];
        while let Some(followed) = path.last_mut() {
            let pointers = &self.objects[followed.object as usize].pointers;
            let Some(pointer) = pointers.get(followed.pointers_read as usize) else {
                self.object_close(followed.object);
                path.pop();
                continue;
            };
            followed.pointers_read += 1;
            let target = pointer.object;
            match self.visits[target as usize] {
                Visit::Unseen if !self.objects[target as usize].bytes.is_empty() => path.push(self.object_open(target)),
                Visit::Ungrouped(position) => self.circle_join(position),
                Visit::Unseen | Visit::Grouped => {}
            }
        }
    }

    fn object_open(&mut self, object: u32) -> Followed {
        let position = self.ungrouped.len() as u32;
        self.visits[object as usize] = Visit::Ungrouped(position);
        self.ungrouped.push(object);
        self.circle_starts.push(position);
        Followed { object, pointers_read: 0 }
    }

    /// Everything met since the object at `position` reaches it again, so all of it is one block.
    fn circle_join(&mut self, position: u32) {
        while self.circle_starts.last().is_some_and(|&start| start > position) {
            self.circle_starts.pop();
        }
    }

    /// Makes a block of what was met since `object`, unless it reaches an object before that.
    fn object_close(&mut self, object: u32) {
        let Visit::Ungrouped(position) = self.visits[object as usize] else { return };
        if self.circle_starts.last() != Some(&position) {
            return;
        }
        self.circle_starts.pop();
        let block_start = self.blocks.members.len();
        for member in self.ungrouped.drain(position as usize..) {
            self.visits[member as usize] = Visit::Grouped;
            self.blocks.members.push(member);
        }
        self.blocks.members[block_start..].sort_unstable();
        self.blocks.ends.push(self.blocks.members.len() as u32);
    }
}

/// The alignment of bytes whose type is not known: a type's size is a multiple of its alignment, so it is at most the
/// largest power of two that divides their count. The words of a shader, R-093, so start at a multiple of four.
pub fn bytes_align(byte_count: usize) -> u32 {
    1 << (byte_count as u64).trailing_zeros().min(ALIGN_LOG_MAX)
}

fn object_align(object: &Object) -> u32 {
    let divides = bytes_align(object.bytes.len());
    object.pointers.first().map_or(divides, |pointer| divides.max(pointer.bytes))
}

/// A place in a constant's data, which the evaluation's budget of bytes keeps far below 4 GiB, R-080.
fn data_offset(offset: u64) -> u32 {
    u32::try_from(offset).expect("a constant's bytes are within the evaluation's budget")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointing(size: usize, pointers: &[Pointer]) -> Object {
        let mut object = Object::written(vec![7; size]);
        object.pointers = pointers.to_vec();
        object
    }

    fn pointer(offset: u64, object: u32, target: u64) -> Pointer {
        Pointer { offset, target, object, bytes: 8 }
    }

    fn data_of(objects: Vec<Object>) -> ConstantData {
        ConstantData::new(&Value::new(objects), 8, |_| unreachable!("no function stands in the value"))
    }

    #[test]
    fn a_block_stands_after_those_it_points_into() {
        let data = data_of(vec![pointing(16, &[pointer(8, 1, 4)]), pointing(12, &[])]);
        assert_eq!(data.blocks.len(), 2);
        assert_eq!(data.block_bytes(&data.blocks[0]), [7; 12]);
        assert_eq!(data.blocks[0].align, 4, "twelve bytes are a multiple of four");
        let relocation = DataRelocation { offset: 8, addend: 4, target: DataTarget::Block(0) };
        assert_eq!(data.block_relocations(&data.blocks[1]), [relocation]);
        assert_eq!(data.block_bytes(&data.blocks[1])[8..], [0; 8], "a relocation fills zeroed bytes");
    }

    #[test]
    fn allocations_in_a_circle_are_one_block() {
        let data = data_of(vec![pointing(8, &[pointer(0, 1, 0)]), pointing(16, &[pointer(8, 0, 0)])]);
        assert_eq!(data.blocks.len(), 1);
        let into = |offset, addend| DataRelocation { offset, addend, target: DataTarget::Itself };
        assert_eq!(data.relocations, [into(0, 16), into(24, 0)], "the second starts at its alignment, sixteen");
    }

    #[test]
    fn an_allocation_beside_a_circle_is_a_block_of_its_own() {
        let circle = [pointing(16, &[pointer(0, 1, 0), pointer(8, 2, 0)]), pointing(8, &[pointer(0, 0, 0)])];
        let data = data_of([&circle[..], &[pointing(12, &[])]].concat());
        assert_eq!(data.blocks.len(), 2);
        assert_eq!(data.block_bytes(&data.blocks[0]), [7; 12]);
        assert_eq!(data.block_bytes(&data.blocks[1]).len(), 24);
    }

    /// R-327: only a load or a store outside the storage is illegal.
    #[test]
    fn a_pointer_outside_its_storage_keeps_its_distance() {
        let targets = [20, 1 << 33, 4u64.wrapping_neg()];
        let pointers: Vec<Pointer> = (0..3).map(|index| pointer(index * 8, 1, targets[index as usize])).collect();
        let data = data_of(vec![pointing(24, &pointers), pointing(8, &[])]);
        let addends: Vec<i64> = data.relocations.iter().map(|relocation| relocation.addend).collect();
        assert_eq!(addends, [20, 1 << 33, -4]);
    }

    #[test]
    fn a_pointer_to_an_allocation_without_bytes_is_not_null() {
        let data = data_of(vec![pointing(8, &[pointer(0, 1, 0)]), pointing(0, &[])]);
        assert_eq!(data.blocks.len(), 1);
        assert_eq!(data.bytes, empty_address(8).to_le_bytes());
        assert!(data.relocations.is_empty());
    }
}
