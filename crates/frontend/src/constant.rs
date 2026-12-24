//! A constant's value as read-only data, R-070, R-290. A value is its own bytes and the allocations it points into; its
//! data is blocks of bytes with relocations, the places that hold an address. `ConstantData::new` makes it:
//!
//! 1. `DataWriter::new` finds each allocation's alignment and the functions the value points at.
//! 2. `objects_by_block` groups the allocations into blocks and orders those.
//! 3. `DataWriter::block_write` writes each block's bytes, then `pointer_write` each of its relocations.

use crate::database::Instance;
use crate::interpret::{Object, Pointer, Value};

/// The address of an allocation without bytes, which nothing reads: not null, and aligned for every type.
pub const EMPTY_ADDRESS: u64 = 1 << 32;
const POINTER_BYTES: usize = 8;
/// The alignment nothing asks more of, a page.
const ALIGN_LOG_MAX: u32 = 12;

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

/// An address in a block: the eight zero bytes at `offset` that hold it, and the `addend` from its target's start. A
/// pointer may lie outside its storage, R-327, so the addend may lead before its target or past it.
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

/// A constant's value as data, its last block the value's own bytes.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ConstantData {
    pub blocks: Vec<DataBlock>,
    pub bytes: Vec<u8>,
    pub relocations: Vec<DataRelocation>,
    /// The stable symbols of the functions it holds the addresses of, R-025.
    pub functions: Vec<String>,
}

impl ConstantData {
    /// The data of a value whose type is aligned to `align`, a function by the stable symbol `symbol` gives.
    pub fn new(value: &Value, align: u32, symbol: impl Fn(Instance) -> String) -> Self {
        let mut writer = DataWriter::new(value.objects(), align, symbol);
        for block in objects_by_block(value.objects()) {
            writer.block_write(&block);
        }
        writer.data
    }

    pub fn block_bytes(&self, block: &DataBlock) -> &[u8] {
        &self.bytes[block.bytes[0] as usize..block.bytes[1] as usize]
    }

    pub fn block_relocations(&self, block: &DataBlock) -> &[DataRelocation] {
        &self.relocations[block.relocations[0] as usize..block.relocations[1] as usize]
    }
}

/// Where an object of the value starts: `offset` bytes into `target`.
#[derive(Clone, Copy)]
struct Placement {
    target: DataTarget,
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
    fn new(objects: &'value [Object], align: u32, symbol: impl Fn(Instance) -> String) -> Self {
        let mut data = ConstantData::default();
        let mut aligns = vec![align];
        aligns.extend(objects.iter().skip(1).map(object_align));
        let mut placements = vec![Placement { target: DataTarget::Itself, offset: 0 }; objects.len()];
        for (index, object) in objects.iter().enumerate() {
            let Some(function) = object.function else { continue };
            placements[index].target = DataTarget::Function(data.functions.len() as u32);
            data.functions.push(symbol(function));
        }
        Self { objects, data, aligns, placements }
    }

    /// One block of the objects `members`, side by side.
    fn block_write(&mut self, members: &[usize]) {
        let bytes_start = self.data.bytes.len();
        let relocations_start = self.data.relocations.len();
        for &member in members {
            let offset = (self.data.bytes.len() - bytes_start).next_multiple_of(self.aligns[member] as usize);
            self.data.bytes.resize(bytes_start + offset, 0);
            self.data.bytes.extend_from_slice(&self.objects[member].bytes);
            self.placements[member] = Placement { target: DataTarget::Itself, offset: data_offset(offset as u64) };
        }
        for &member in members {
            for pointer in &self.objects[member].pointers {
                self.pointer_write(bytes_start, self.placements[member].offset, pointer);
            }
        }
        let block = DataTarget::Block(self.data.blocks.len() as u32);
        self.data.blocks.push(DataBlock {
            align: members.iter().map(|&member| self.aligns[member]).max().expect("a block holds an object"),
            bytes: [bytes_start as u32, data_offset(self.data.bytes.len() as u64)],
            relocations: [relocations_start as u32, self.data.relocations.len() as u32],
        });
        for &member in members {
            self.placements[member].target = block;
        }
    }

    /// A pointer of the object at `object_offset` of the block whose bytes start at `bytes_start`.
    fn pointer_write(&mut self, bytes_start: usize, object_offset: u32, pointer: &Pointer) {
        let offset = object_offset + data_offset(pointer.offset);
        let pointee = &self.objects[pointer.object as usize];
        if pointee.bytes.is_empty() && pointee.function.is_none() {
            let slot = bytes_start + offset as usize;
            let address = EMPTY_ADDRESS.wrapping_add(pointer.target);
            self.data.bytes[slot..slot + POINTER_BYTES].copy_from_slice(&address.to_le_bytes());
            return;
        }
        let placement = self.placements[pointer.object as usize];
        // The offset wraps as an address does, so one before the storage is negative.
        let addend = i64::from(placement.offset).wrapping_add(pointer.target as i64);
        self.data.relocations.push(DataRelocation { offset, addend, target: placement.target });
    }
}

/// The objects of each block, a block after those it points into. An object with bytes is a block of its own, so equal
/// allocations of a program's constants are equal blocks; those that point into each other in a circle are one block.
fn objects_by_block(objects: &[Object]) -> Vec<Vec<usize>> {
    let mut search = BlockSearch {
        objects,
        visits: vec![Visit::Unseen; objects.len()],
        ungrouped: Vec::new(),
        circle_starts: Vec::new(),
        blocks: Vec::with_capacity(objects.len()),
    };
    search.objects_follow(0);
    search.blocks
}

/// The search for the strongly connected objects along a path, Gabow's algorithm.
struct BlockSearch<'value> {
    objects: &'value [Object],
    visits: Vec<Visit>,
    /// The objects met whose block is not known yet, in the order they were met.
    ungrouped: Vec<usize>,
    /// The positions in `ungrouped` where what may still be a block begins.
    circle_starts: Vec<usize>,
    blocks: Vec<Vec<usize>>,
}

#[derive(Clone, Copy)]
enum Visit {
    Unseen,
    /// Met, and at this position of `ungrouped`.
    Ungrouped(usize),
    Grouped,
}

const _: () = assert!(size_of::<Visit>() == 16);

/// An object whose pointers are being followed.
struct Followed {
    object: usize,
    pointers_read: usize,
}

impl BlockSearch<'_> {
    /// Follows every pointer from `root` on, without recursion since a chain of them has any length.
    fn objects_follow(&mut self, root: usize) {
        let mut path = vec![self.object_open(root)];
        while let Some(followed) = path.last_mut() {
            let Some(pointer) = self.objects[followed.object].pointers.get(followed.pointers_read) else {
                self.object_close(followed.object);
                path.pop();
                continue;
            };
            followed.pointers_read += 1;
            let target = pointer.object as usize;
            match self.visits[target] {
                Visit::Unseen if !self.objects[target].bytes.is_empty() => path.push(self.object_open(target)),
                Visit::Ungrouped(position) => self.circle_join(position),
                Visit::Unseen | Visit::Grouped => {}
            }
        }
    }

    fn object_open(&mut self, object: usize) -> Followed {
        let position = self.ungrouped.len();
        self.visits[object] = Visit::Ungrouped(position);
        self.ungrouped.push(object);
        self.circle_starts.push(position);
        Followed { object, pointers_read: 0 }
    }

    /// Everything met since the object at `position` reaches it again, so all of it is one block.
    fn circle_join(&mut self, position: usize) {
        while self.circle_starts.last().is_some_and(|&start| start > position) {
            self.circle_starts.pop();
        }
    }

    /// Makes a block of what was met since `object`, unless it reaches an object before that.
    fn object_close(&mut self, object: usize) {
        let Visit::Ungrouped(position) = self.visits[object] else { return };
        if self.circle_starts.last() != Some(&position) {
            return;
        }
        self.circle_starts.pop();
        let block = self.ungrouped.split_off(position);
        for &member in &block {
            self.visits[member] = Visit::Grouped;
        }
        self.blocks.push(block);
    }
}

/// The alignment of bytes whose type is not known: a type's size is a multiple of its alignment, so it is at most the
/// largest power of two that divides their count. The words of a shader, R-093, so start at a multiple of four.
pub fn bytes_align(byte_count: usize) -> u32 {
    1 << (byte_count as u64).trailing_zeros().min(ALIGN_LOG_MAX)
}

fn object_align(object: &Object) -> u32 {
    let divides = bytes_align(object.bytes.len());
    if object.pointers.is_empty() { divides } else { divides.max(POINTER_BYTES as u32) }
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
        Pointer { offset, target, object }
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
        assert_eq!(data.bytes, EMPTY_ADDRESS.to_le_bytes());
        assert!(data.relocations.is_empty());
    }
}
