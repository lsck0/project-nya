//! Compile time memory, COMPILER_SPEC, Compile time memory: the arena of one evaluation, its allocations, registers and
//! frames, all on the heap, and a value taken out of it in the canonical form of R-289.
//!
//! An allocation is its bytes, a bit per byte for initialization and its pointers' relocations. A pointer in a register
//! or in memory is its host address beside the allocation it was derived from, so an access through one whose target
//! ended or outside it is found, and no address is ever read as a number. A slot of the allocation table is used
//! again after its allocation ends, under its next id, and never once its ids are used up.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::scalar::float_canonical;
use super::{Budget, Cause};
use crate::database::Instance;
use crate::lang::{Scalar, TrapKind};

/// The bytes a stored pointer takes on every target of R-002.
pub(super) const POINTER_BYTES: u64 = 8;
/// What an allocation, a frame and a register count toward the byte budget of R-080 beside an allocation's own bytes:
/// fixed numbers, so a budget depends on the program alone.
pub(super) const ALLOCATION_COST: u64 = 64;
pub(super) const FRAME_COST: u64 = 64;
pub(super) const REGISTER_COST: u64 = 16;
/// The bytes of an ended allocation's buffer kept for the next one of its slot.
const BUFFER_KEPT_BYTES_MAX: usize = 4096;
/// The function of an allocation that is no function's address.
const FUNCTION_NONE: u32 = u32::MAX;

/// A register of a frame's window: a scalar's bits, zero above its width, or a pointer, its address in the low half
/// and its allocation's `Handle` in the high one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Register(pub u128);

const _: () = assert!(size_of::<Register>() as u64 == REGISTER_COST);

impl Register {
    /// The address that is none, what `none` of a `?*T` holds, R-254. It names no storage.
    pub(super) const NULL: Register = Register(0);

    pub(super) fn is_null(self) -> bool {
        self.address() == 0
    }

    fn pointer(address: u64, handle: Handle) -> Self {
        Self(u128::from(address) | u128::from(handle.0) << 64)
    }

    fn address(self) -> u64 {
        self.0 as u64
    }

    fn handle(self) -> Handle {
        Handle((self.0 >> 64) as u64)
    }

    /// The pointer `bytes` on, wrapping, its provenance kept, R-327.
    pub(super) fn step(self, bytes: u64) -> Self {
        Self::pointer(self.address().wrapping_add(bytes), self.handle())
    }
}

/// Which allocation a pointer was derived from: its slot in the table below its id, which counts the slot's allocations
/// from 1, so the zero handle is the null address's and names none.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
struct Handle(u64);

const _: () = assert!(size_of::<Handle>() == 8);

impl Handle {
    fn new(slot: u32, id: u32) -> Self {
        Self(u64::from(id) << 32 | u64::from(slot))
    }

    fn slot(self) -> usize {
        self.0 as u32 as usize
    }

    fn id(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// A pointer stored at `offset`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Relocation {
    offset: u64,
    handle: Handle,
}

const _: () = assert!(size_of::<Relocation>() == 16);

#[derive(Debug)]
struct Allocation {
    /// Never moved while the allocation lives, since pointers hold their addresses.
    bytes: Vec<u8>,
    /// A bit per byte, set once the byte is written; padding never is.
    initialized: Vec<u64>,
    /// Sorted by offset, none overlapping another.
    relocations: Vec<Relocation>,
    /// Which of its slot's allocations this is, or, once it ended, the next will be; 0 when there is none left.
    id: u32,
    /// The function whose address this is, or `FUNCTION_NONE`.
    function: u32,
}

const _: () = assert!(size_of::<Allocation>() == 80);

/// A call being run.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub function: u32,
    /// The instruction to run next; for a frame that called, the one after its call.
    pub cursor: u32,
    /// The first register of its window.
    pub window: u32,
    /// The first of `Arena::owned` that is its own storage.
    pub owned: u32,
    /// The first of `Arena::owned` that ends with it: its own, or the arguments a tail call left it, R-390.
    pub arguments: u32,
    /// Whether a tail call replaced the call that began it.
    pub replaced: bool,
    /// The evaluation's steps, live bytes and peak before the call.
    pub steps: u64,
    pub live: u64,
    pub peak: u64,
}

const _: () = assert!(size_of::<Frame>() as u64 <= FRAME_COST);

/// What a register or an argument holds, as a value taken out of the arena needs to know it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// No value: `void`, or `noreturn` after which nothing runs.
    Nothing,
    /// The low bytes of the register.
    Scalar(u8),
    /// A pointer or a function value.
    Pointer,
    /// An aggregate of this many bytes, the register pointing to them.
    Aggregate(u64),
}

const _: () = assert!(size_of::<Class>() == 16);

impl Class {
    pub fn size(self) -> u64 {
        match self {
            Self::Nothing => 0,
            Self::Scalar(size) => u64::from(size),
            Self::Pointer => POINTER_BYTES,
            Self::Aggregate(size) => size,
        }
    }
}

/// The memory of one evaluation. `bytes_allowed` is what it may count before `large_begin` is asked, and `large` stands
/// last, since the permit goes once the memory above it is freed. `free` are the table's slots whose allocation ended,
/// `owned` those of the storage frames own, each frame's after its caller's, and `moved` the pointers of the copy being
/// made, kept for the next one.
#[derive(Debug)]
pub(super) struct Arena {
    pub registers: Vec<Register>,
    pub frames: Vec<Frame>,
    allocations: Vec<Allocation>,
    free: Vec<u32>,
    owned: Vec<u32>,
    moved: Vec<Relocation>,
    /// What the storage every call shares counts, the program's literals and its functions' addresses: apart from
    /// `live`, so what a call counts is the same when an earlier one read them first.
    pub interned: u64,
    pub live: u64,
    /// The most `live` was since the running frame began.
    pub peak: u64,
    /// The most `live` was at all. With `interned` it is what an evaluation reports, never more than its budget.
    pub live_max: u64,
    pub budget: u64,
    bytes_allowed: u64,
    large: Option<LargeHeld>,
}

impl Arena {
    pub(super) fn new(budget: u64) -> Self {
        Self {
            registers: Vec::new(),
            frames: Vec::new(),
            allocations: Vec::new(),
            free: Vec::new(),
            owned: Vec::new(),
            moved: Vec::new(),
            interned: 0,
            live: 0,
            peak: 0,
            live_max: 0,
            budget,
            bytes_allowed: budget.min(SHARED_BYTES_MAX),
            large: None,
        }
    }

    /// Counts `bytes` as live, refusing what would pass the budget.
    pub(super) fn charge(&mut self, bytes: u64) -> Result<(), Cause> {
        let live = self.live.saturating_add(bytes);
        self.bytes_allow(live.saturating_add(self.interned))?;
        self.live = live;
        self.peak_raise(live);
        Ok(())
    }

    /// Refuses a count of `bytes` past the budget, and takes the permit for the first past `SHARED_BYTES_MAX`.
    #[inline]
    fn bytes_allow(&mut self, bytes: u64) -> Result<(), Cause> {
        if bytes <= self.bytes_allowed { Ok(()) } else { self.large_begin(bytes) }
    }

    #[cold]
    fn large_begin(&mut self, bytes: u64) -> Result<(), Cause> {
        if bytes > self.budget {
            return Err(Cause::Exceeded(Budget::Bytes));
        }
        self.large = Some(LargeHeld::take());
        self.bytes_allowed = self.budget;
        Ok(())
    }

    /// Counts that `live` was this much.
    pub(super) fn peak_raise(&mut self, live: u64) {
        self.peak = self.peak.max(live);
        self.live_max = self.live_max.max(live);
    }

    // ------------------------------------------------------------------------------------------------ allocations

    /// Uninitialized storage that lives as long as the evaluation.
    pub(super) fn allocate(&mut self, size: u64) -> Result<Register, Cause> {
        self.charge(size.saturating_add(ALLOCATION_COST))?;
        Ok(self.slot_take(size))
    }

    /// `allocate` for what the whole program shares.
    fn allocate_interned(&mut self, size: u64) -> Result<Register, Cause> {
        let interned = self.interned.saturating_add(size).saturating_add(ALLOCATION_COST);
        self.bytes_allow(interned.saturating_add(self.live_max))?;
        self.interned = interned;
        Ok(self.slot_take(size))
    }

    fn slot_take(&mut self, size: u64) -> Register {
        let length = size as usize;
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None => {
                self.allocations.push(Allocation {
                    bytes: Vec::new(),
                    initialized: Vec::new(),
                    relocations: Vec::new(),
                    id: 1,
                    function: FUNCTION_NONE,
                });
                (self.allocations.len() - 1) as u32
            }
        };
        let allocation = &mut self.allocations[slot as usize];
        allocation.bytes.resize(length, 0);
        allocation.initialized.resize(length.div_ceil(64), 0);
        Register::pointer(address_of(&allocation.bytes), Handle::new(slot, allocation.id))
    }

    /// Uninitialized storage of the running frame, `released` with it at the latest.
    pub(super) fn allocate_owned(&mut self, size: u64) -> Result<Register, Cause> {
        let pointer = self.allocate(size)?;
        self.owned.push(pointer.handle().slot() as u32);
        Ok(pointer)
    }

    /// The address of a function, by its index in the interpreter's table.
    pub(super) fn allocate_function(&mut self, function: u32) -> Result<Register, Cause> {
        let pointer = self.allocate_interned(1)?;
        self.allocations[pointer.handle().slot()].function = function;
        Ok(pointer)
    }

    /// The function a pointer is the address of.
    pub(super) fn function_at(&self, pointer: Register) -> Result<u32, Cause> {
        let (slot, start) = self.locate(pointer, 0, 0)?;
        match self.allocations[slot].function {
            FUNCTION_NONE => Err(Cause::Trap(TrapKind::Memory)),
            _ if start != 0 => Err(Cause::Trap(TrapKind::Memory)),
            function => Ok(function),
        }
    }

    pub(super) fn owned_count(&self) -> u32 {
        self.owned.len() as u32
    }

    /// Ends the storage `start..end` of `owned`, what lies past it moving down.
    pub(super) fn release(&mut self, start: u32, end: u32) {
        for index in start as usize..end as usize {
            let slot = self.owned[index];
            let allocation = &mut self.allocations[slot as usize];
            self.live -= allocation.bytes.len() as u64 + ALLOCATION_COST;
            allocation.id = allocation.id.wrapping_add(1);
            allocation.function = FUNCTION_NONE;
            allocation.relocations.clear();
            allocation.initialized.clear();
            allocation.bytes.clear();
            if allocation.bytes.capacity() > BUFFER_KEPT_BYTES_MAX {
                (allocation.bytes, allocation.initialized) = (Vec::new(), Vec::new());
            }
            if allocation.id != 0 {
                self.free.push(slot);
            }
        }
        self.owned.drain(start as usize..end as usize);
    }

    // --------------------------------------------------------------------------------------------------- accesses

    /// The slot and the offset an access of `size` bytes `offset` past `pointer` reaches, a `memory` trap when its
    /// allocation ended or the access leaves it, R-325.
    fn locate(&self, pointer: Register, offset: u64, size: u64) -> Result<(usize, usize), Cause> {
        let handle = pointer.handle();
        let found = self.allocations.get(handle.slot()).filter(|allocation| allocation.id == handle.id());
        let Some(allocation) = found.filter(|_| handle.id() != 0) else { return Err(Cause::Trap(TrapKind::Memory)) };
        let start = pointer.address().wrapping_sub(address_of(&allocation.bytes)).wrapping_add(offset);
        let length = allocation.bytes.len() as u64;
        if start > length || size > length - start {
            return Err(Cause::Trap(TrapKind::Memory));
        }
        Ok((handle.slot(), start as usize))
    }

    /// The bits of the `size` bytes of a scalar.
    pub(super) fn load(&self, pointer: Register, offset: u64, size: u64) -> Result<u128, Cause> {
        let (slot, start) = self.locate(pointer, offset, size)?;
        let allocation = &self.allocations[slot];
        let end = start + size as usize;
        if !bits_all_set(&allocation.initialized, start, end) {
            return Err(Cause::Trap(TrapKind::Uninitialized));
        }
        if !relocations_within(&allocation.relocations, start, end).is_empty() {
            return Err(Cause::Trap(TrapKind::Memory));
        }
        Ok(scalar_read(&allocation.bytes[start..end]))
    }

    pub(super) fn load_pointer(&self, pointer: Register, offset: u64) -> Result<Register, Cause> {
        let (slot, start) = self.locate(pointer, offset, POINTER_BYTES)?;
        let allocation = &self.allocations[slot];
        let end = start + POINTER_BYTES as usize;
        if !bits_all_set(&allocation.initialized, start, end) {
            return Err(Cause::Trap(TrapKind::Uninitialized));
        }
        match &allocation.relocations[relocations_within(&allocation.relocations, start, end)] {
            [] if allocation.bytes[start..end] == [0; POINTER_BYTES as usize] => Ok(Register::NULL),
            &[Relocation { offset, handle }] if offset == start as u64 => {
                let mut bytes = [0; POINTER_BYTES as usize];
                bytes.copy_from_slice(&allocation.bytes[start..end]);
                Ok(Register::pointer(u64::from_le_bytes(bytes), handle))
            }
            _ => Err(Cause::Trap(TrapKind::Memory)),
        }
    }

    pub(super) fn store(&mut self, pointer: Register, offset: u64, size: u64, bits: u128) -> Result<(), Cause> {
        let (slot, start) = self.locate(pointer, offset, size)?;
        let allocation = &mut self.allocations[slot];
        let end = start + size as usize;
        relocations_drop(allocation, start, end);
        scalar_write(&mut allocation.bytes[start..end], bits);
        bits_write(&mut allocation.initialized, start, end, true);
        Ok(())
    }

    pub(super) fn store_pointer(&mut self, pointer: Register, offset: u64, value: Register) -> Result<(), Cause> {
        self.store(pointer, offset, POINTER_BYTES, u128::from(value.address()))?;
        if value == Register::NULL {
            return Ok(());
        }
        let (slot, start) = self.locate(pointer, offset, POINTER_BYTES)?;
        let relocations = &mut self.allocations[slot].relocations;
        let index = relocations.partition_point(|relocation| relocation.offset < start as u64);
        relocations.insert(index, Relocation { offset: start as u64, handle: value.handle() });
        Ok(())
    }

    /// Copies bytes, their initialization and their pointers; the ranges may overlap.
    pub(super) fn copy(&mut self, destination: Register, source: Register, size: u64) -> Result<(), Cause> {
        let (from, from_start) = self.locate(source, 0, size)?;
        let (to, to_start) = self.locate(destination, 0, size)?;
        let length = size as usize;
        self.moved_pointers_read(from, from_start..from_start + length, to_start)?;
        if from == to {
            let allocation = &mut self.allocations[to];
            allocation.bytes.copy_within(from_start..from_start + length, to_start);
            bits_copy_within(&mut allocation.initialized, to_start, from_start..from_start + length);
        } else if let Ok([read, written]) = self.allocations.get_disjoint_mut([from, to]) {
            written.bytes[to_start..to_start + length].copy_from_slice(&read.bytes[from_start..from_start + length]);
            bits_copy(&mut written.initialized, to_start, &read.initialized, from_start, length);
        }
        relocations_replace(&mut self.allocations[to], to_start..to_start + length, &self.moved);
        Ok(())
    }

    /// Lists in `moved` the pointers of a copied range as they stand from `to_start` on, a `memory` trap when the range
    /// holds a part of one.
    fn moved_pointers_read(&mut self, slot: usize, copied: Range<usize>, to_start: usize) -> Result<(), Cause> {
        self.moved.clear();
        let relocations = &self.allocations[slot].relocations;
        for relocation in &relocations[relocations_within(relocations, copied.start, copied.end)] {
            let starts_before = relocation.offset < copied.start as u64;
            if starts_before || relocation.offset + POINTER_BYTES > copied.end as u64 {
                return Err(Cause::Trap(TrapKind::Memory));
            }
            let offset = relocation.offset - copied.start as u64 + to_start as u64;
            self.moved.push(Relocation { offset, ..*relocation });
        }
        Ok(())
    }

    // ----------------------------------------------------------------------------------------------------- values

    /// The value of the registers side by side, each at the next multiple of 16 bytes, and everything they point to,
    /// `None` when it takes more than `bytes_max`. A pointer into an allocation that ended is an error or, where
    /// `ended` says so, one to an object without bytes, as `meta.dangling`'s is, which the interning walk of a typed
    /// value names. `function` names a function by its index.
    pub(super) fn value_read(
        &self,
        parts: &[(Class, Register)],
        bytes_max: u64,
        ended: bool,
        function: impl Fn(u32) -> Instance,
    ) -> Result<Option<Value>, Cause> {
        let mut root = Object::default();
        let mut found: Vec<Handle> = Vec::new();
        let mut numbers: BTreeMap<Handle, u32> = BTreeMap::new();
        let mut pointer_out = |offset: u64, pointer: Register, found: &mut Vec<Handle>| {
            let (handle, target) = match self.locate_target(pointer) {
                Ok(slot) => {
                    (pointer.handle(), pointer.address().wrapping_sub(address_of(&self.allocations[slot].bytes)))
                }
                Err(_) if ended => (Handle::default(), 0),
                Err(cause) => return Err(cause),
            };
            let object = *numbers.entry(handle).or_insert_with(|| {
                found.push(handle);
                found.len() as u32
            });
            Ok(Pointer { offset, target, object })
        };
        let mut bytes = 0;
        for &(class, register) in parts {
            let start = root.bytes.len().next_multiple_of(ROOT_ALIGN);
            let size = class.size();
            bytes += size;
            if bytes > bytes_max {
                return Ok(None);
            }
            let end = start + size as usize;
            root.bytes.resize(end, 0);
            root.initialized.resize(end.div_ceil(64), 0);
            match class {
                Class::Nothing => {}
                Class::Scalar(size) => {
                    root.bytes[start..end].copy_from_slice(&register.0.to_le_bytes()[..usize::from(size)]);
                    bits_write(&mut root.initialized, start, end, true);
                }
                Class::Pointer if register == Register::NULL => bits_write(&mut root.initialized, start, end, true),
                Class::Pointer => {
                    root.pointers.push(pointer_out(start as u64, register, &mut found)?);
                    bits_write(&mut root.initialized, start, end, true);
                }
                Class::Aggregate(_) => {
                    let (slot, from) = self.locate(register, 0, size)?;
                    let allocation = &self.allocations[slot];
                    root.bytes[start..end].copy_from_slice(&allocation.bytes[from..from + size as usize]);
                    bits_copy(&mut root.initialized, start, &allocation.initialized, from, size as usize);
                    let within = relocations_within(&allocation.relocations, from, from + size as usize);
                    for relocation in &allocation.relocations[within] {
                        let offset = relocation.offset - from as u64 + start as u64;
                        let pointer = self.pointer_stored(allocation, *relocation);
                        root.pointers.push(pointer_out(offset, pointer, &mut found)?);
                    }
                }
            }
        }
        let mut objects = vec![root];
        let mut next = 0;
        while let Some(&handle) = found.get(next) {
            next += 1;
            if handle == Handle::default() {
                objects.push(Object::default());
                continue;
            }
            let allocation = &self.allocations[handle.slot()];
            bytes += allocation.bytes.len() as u64;
            if bytes > bytes_max {
                return Ok(None);
            }
            if allocation.function != FUNCTION_NONE {
                objects.push(Object { function: Some(function(allocation.function)), ..Object::default() });
                continue;
            }
            let mut object = Object {
                bytes: allocation.bytes.clone(),
                initialized: allocation.initialized.clone(),
                ..Object::default()
            };
            for &relocation in &allocation.relocations {
                let pointer = self.pointer_stored(allocation, relocation);
                object.pointers.push(pointer_out(relocation.offset, pointer, &mut found)?);
            }
            objects.push(object);
        }
        Ok(Some(Value::new(objects)))
    }

    fn pointer_stored(&self, allocation: &Allocation, relocation: Relocation) -> Register {
        let start = relocation.offset as usize;
        let mut bytes = [0; POINTER_BYTES as usize];
        bytes.copy_from_slice(&allocation.bytes[start..start + POINTER_BYTES as usize]);
        Register::pointer(u64::from_le_bytes(bytes), relocation.handle)
    }

    /// The slot of the allocation a pointer of a final value names, R-290; where in it the pointer stands is not
    /// checked.
    fn locate_target(&self, pointer: Register) -> Result<usize, Cause> {
        let handle = pointer.handle();
        match self.allocations.get(handle.slot()) {
            Some(allocation) if allocation.id == handle.id() && handle.id() != 0 => Ok(handle.slot()),
            _ => Err(Cause::Dangling(None)),
        }
    }

    /// Writes a value into the arena, each of its objects an allocation, `shared` by the whole program or the running
    /// call's, and points to the first; `function` gives the address of each function among them in turn.
    pub(super) fn value_write(
        &mut self,
        value: &Value,
        shared: bool,
        mut function: impl FnMut() -> Register,
    ) -> Result<Register, Cause> {
        let mut placed = Vec::with_capacity(value.objects.len());
        for object in &value.objects {
            placed.push(match object.function {
                Some(_) => function(),
                None => self.object_write(object, shared)?,
            });
        }
        for (object, &register) in value.objects.iter().zip(&placed) {
            for pointer in &object.pointers {
                self.store_pointer(register, pointer.offset, placed[pointer.object as usize].step(pointer.target))?;
            }
        }
        Ok(placed[0])
    }

    /// Writes an object without its pointers.
    fn object_write(&mut self, object: &Object, shared: bool) -> Result<Register, Cause> {
        let size = object.bytes.len() as u64;
        let register = if shared { self.allocate_interned(size)? } else { self.allocate(size)? };
        let allocation = &mut self.allocations[register.handle().slot()];
        allocation.bytes.copy_from_slice(&object.bytes);
        allocation.initialized.copy_from_slice(&object.initialized);
        Ok(register)
    }

    /// Writes the bytes of a value without pointers to storage of its size.
    pub(super) fn value_store(&mut self, destination: Register, value: &Value) -> Result<(), Cause> {
        let object = &value.objects[0];
        let (slot, start) = self.locate(destination, 0, object.bytes.len() as u64)?;
        let allocation = &mut self.allocations[slot];
        relocations_drop(allocation, start, start + object.bytes.len());
        allocation.bytes[start..start + object.bytes.len()].copy_from_slice(&object.bytes);
        bits_copy(&mut allocation.initialized, start, &object.initialized, 0, object.bytes.len());
        Ok(())
    }

    /// Storage that holds `bytes` for the whole evaluation.
    pub(super) fn bytes_write(&mut self, bytes: &[u8]) -> Result<Register, Cause> {
        let register = self.allocate_interned(bytes.len() as u64)?;
        let allocation = &mut self.allocations[register.handle().slot()];
        allocation.bytes.copy_from_slice(bytes);
        bits_write(&mut allocation.initialized, 0, bytes.len(), true);
        Ok(register)
    }
}

fn address_of(bytes: &[u8]) -> u64 {
    bytes.as_ptr().addr() as u64
}

/// The bits of a scalar's bytes. The sizes a program reads most are copied as one word each, since every round of a
/// loop comes here.
fn scalar_read(bytes: &[u8]) -> u128 {
    if let Ok(bytes) = bytes.try_into() {
        return u128::from(u64::from_le_bytes(bytes));
    }
    if let &[byte] = bytes {
        return u128::from(byte);
    }
    let mut bits = [0; 16];
    bits[..bytes.len()].copy_from_slice(bytes);
    u128::from_le_bytes(bits)
}

/// Writes the low bits of `bits` to a scalar's bytes, `scalar_read`'s counterpart.
fn scalar_write(bytes: &mut [u8], bits: u128) {
    if let Ok(bytes) = <&mut [u8; 8]>::try_from(&mut *bytes) {
        *bytes = (bits as u64).to_le_bytes();
        return;
    }
    if let [byte] = bytes {
        *byte = bits as u8;
        return;
    }
    let length = bytes.len();
    bytes.copy_from_slice(&bits.to_le_bytes()[..length]);
}

// ------------------------------------------------------------------------------------------------ relocation ranges

/// The relocations whose bytes overlap `start..end`.
fn relocations_within(relocations: &[Relocation], start: usize, end: usize) -> Range<usize> {
    if relocations.is_empty() || start == end {
        return 0..0;
    }
    let first = relocations.partition_point(|relocation| relocation.offset + POINTER_BYTES <= start as u64);
    let last = relocations.partition_point(|relocation| relocation.offset < end as u64);
    first..last.max(first)
}

/// Drops the pointers `start..end` overlaps, whole, so no part of an address stays readable. Most storage holds none,
/// so that check alone stands inline in a store, as the case of one word does in the bit ranges below.
#[inline]
fn relocations_drop(allocation: &mut Allocation, start: usize, end: usize) {
    if !allocation.relocations.is_empty() {
        relocations_overlapping_drop(allocation, start, end);
    }
}

#[inline(never)]
fn relocations_overlapping_drop(allocation: &mut Allocation, start: usize, end: usize) {
    for relocation in allocation.relocations.drain(relocations_within(&allocation.relocations, start, end)) {
        let offset = relocation.offset as usize;
        bits_write(&mut allocation.initialized, offset, offset + POINTER_BYTES as usize, false);
    }
}

/// Puts `moved` in the place of the pointers that `written`, just copied to, overlaps. One that began before it or ended
/// past it leaves its other bytes unwritten, so no part of an address stays readable.
fn relocations_replace(allocation: &mut Allocation, written: Range<usize>, moved: &[Relocation]) {
    if allocation.relocations.is_empty() && moved.is_empty() {
        return;
    }
    let overlapped = relocations_within(&allocation.relocations, written.start, written.end);
    for relocation in &allocation.relocations[overlapped.clone()] {
        let start = relocation.offset as usize;
        let end = start + POINTER_BYTES as usize;
        if start < written.start {
            bits_write(&mut allocation.initialized, start, written.start, false);
        }
        if end > written.end {
            bits_write(&mut allocation.initialized, written.end, end, false);
        }
    }
    allocation.relocations.splice(overlapped, moved.iter().copied());
}

// ------------------------------------------------------------------------------------------------------- bit ranges

/// Each word of a bit set that `start..end` touches, with the mask of its bits there.
fn bit_words(start: usize, end: usize) -> impl DoubleEndedIterator<Item = (usize, u64)> {
    let words = if start < end { start / 64..end.div_ceil(64) } else { 0..0 };
    words.map(move |word| {
        let low = start.max(word * 64) - word * 64;
        let high = end.min(word * 64 + 64) - word * 64;
        (word, u64::MAX >> (64 - (high - low)) << low)
    })
}

/// The mask of the bits `start..end` where one word holds them all, as it does for a scalar that is aligned.
#[inline]
fn word_mask(start: usize, end: usize) -> Option<u64> {
    let length = end - start;
    let low = start % 64;
    (length > 0 && low + length <= 64).then(|| u64::MAX >> (64 - length) << low)
}

#[inline]
fn bits_all_set(words: &[u64], start: usize, end: usize) -> bool {
    match word_mask(start, end) {
        Some(mask) => words[start / 64] & mask == mask,
        None => bits_all_set_across_words(words, start, end),
    }
}

#[inline(never)]
fn bits_all_set_across_words(words: &[u64], start: usize, end: usize) -> bool {
    bit_words(start, end).all(|(word, mask)| words[word] & mask == mask)
}

#[inline]
fn bits_write(words: &mut [u64], start: usize, end: usize, set: bool) {
    match word_mask(start, end) {
        Some(mask) => word_write(&mut words[start / 64], mask, set),
        None => bits_write_across_words(words, start, end, set),
    }
}

#[inline(never)]
fn bits_write_across_words(words: &mut [u64], start: usize, end: usize, set: bool) {
    for (word, mask) in bit_words(start, end) {
        word_write(&mut words[word], mask, set);
    }
}

fn word_write(word: &mut u64, mask: u64, set: bool) {
    *word = if set { *word | mask } else { *word & !mask };
}

/// The bits from `start` on, as many as `mask` holds, moved to where those of `mask` lie.
#[inline]
fn bits_moved(words: &[u64], start: usize, mask: u64) -> u64 {
    let shift = start % 64;
    let low = words[start / 64] >> shift;
    let high = if shift == 0 { 0 } else { words.get(start / 64 + 1).map_or(0, |next| next << (64 - shift)) };
    (low | high) << mask.trailing_zeros() & mask
}

/// Copies `length` bits of another set from its bit `from` to bit `to`.
fn bits_copy(words: &mut [u64], to: usize, source: &[u64], from: usize, length: usize) {
    for (word, mask) in bit_words(to, to + length) {
        let first = word * 64 + mask.trailing_zeros() as usize;
        words[word] = words[word] & !mask | bits_moved(source, from + first - to, mask);
    }
}

/// Copies the bits `from` of a set to its bit `to` and on; the ranges may overlap.
fn bits_copy_within(words: &mut [u64], to: usize, from: Range<usize>) {
    let length = from.len();
    let from = from.start;
    let mut copy_word = |(word, mask): (usize, u64)| {
        let first = word * 64 + mask.trailing_zeros() as usize;
        words[word] = words[word] & !mask | bits_moved(words, from + first - to, mask);
    };
    // No word is written before what it holds of the source is read.
    if to <= from {
        bit_words(to, to + length).for_each(&mut copy_word);
    } else {
        bit_words(to, to + length).rev().for_each(&mut copy_word);
    }
}

// ----------------------------------------------------------------------------------------------------------- values

/// The alignment of each part of a value that is several registers side by side.
pub(super) const ROOT_ALIGN: usize = 16;

/// A compile time value in its canonical form, R-289: its own bytes, the first object, and every object it points to
/// in depth-first order, so equal value graphs are equal whatever allocations held them. An unwritten byte, padding
/// among them, is zero and marked, and a pointer's bytes are zero beside its entry, so no address is part of a value.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Value {
    objects: Vec<Object>,
}

/// One allocation of a value.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Object {
    pub bytes: Vec<u8>,
    /// A bit per byte, set where the byte is written.
    pub initialized: Vec<u64>,
    /// Sorted by offset.
    pub pointers: Vec<Pointer>,
    /// The function this is the address of, its other fields empty.
    pub function: Option<Instance>,
}

/// A pointer at `offset` of its object, `target` bytes into another.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Pointer {
    pub offset: u64,
    pub target: u64,
    pub object: u32,
}

const _: () = assert!(size_of::<Object>() == 80);
const _: () = assert!(size_of::<Pointer>() == 24);

impl Object {
    pub fn unwritten(size: usize) -> Self {
        Self { bytes: vec![0; size], initialized: vec![0; size.div_ceil(64)], ..Self::default() }
    }

    /// An object whose bytes are all written.
    pub fn written(bytes: Vec<u8>) -> Self {
        let mut object = Self::unwritten(bytes.len());
        object.mark(0, bytes.len(), true);
        Self { bytes, ..object }
    }

    pub fn is_written(&self, start: usize, end: usize) -> bool {
        bits_all_set(&self.initialized, start, end)
    }

    /// Marks the bytes `start..end` written or not.
    pub fn mark(&mut self, start: usize, end: usize, written: bool) {
        bits_write(&mut self.initialized, start, end, written);
    }

    /// The runs of written bytes.
    fn runs(&self) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for index in (0..self.bytes.len()).filter(|&index| self.is_written(index, index + 1)) {
            match runs.last_mut() {
                Some((_, end)) if *end == index => *end += 1,
                _ => runs.push((index, index + 1)),
            }
        }
        runs
    }
}

/// Makes the bytes zero that a word of the bit set says are not written.
fn unwritten_clear(bytes: &mut [u8], written: u64) {
    for (index, byte) in bytes.iter_mut().enumerate() {
        if written >> index & 1 == 0 {
            *byte = 0;
        }
    }
}

impl Value {
    /// The canonical form of the graph of `objects` whose value is the first: the others in depth-first order from it,
    /// each pointer's target followed at its first use, and those nothing reaches left out.
    pub fn new(mut objects: Vec<Object>) -> Self {
        assert!(!objects.is_empty(), "a value has its own bytes");
        for object in &mut objects {
            object.pointers.sort_by_key(|pointer| pointer.offset);
            for pointer in &object.pointers {
                let start = pointer.offset as usize;
                object.bytes[start..start + POINTER_BYTES as usize].fill(0);
            }
            for (bytes, &written) in object.bytes.chunks_mut(u64::BITS as usize).zip(&object.initialized) {
                if written != u64::MAX {
                    unwritten_clear(bytes, written);
                }
            }
        }
        // Whatever points into the only object, it is the first.
        if objects.len() == 1 {
            return Self { objects };
        }
        const UNSEEN: u32 = u32::MAX;
        let mut numbers = vec![UNSEEN; objects.len()];
        let mut order = vec![0];
        numbers[0] = 0;
        // Each object being followed with its next pointer.
        let mut path = vec![(0, 0)];
        while let Some((object, next)) = path.last_mut() {
            let Some(pointer) = objects[*object].pointers.get(*next) else {
                path.pop();
                continue;
            };
            *next += 1;
            let target = pointer.object as usize;
            if numbers[target] == UNSEEN {
                numbers[target] = order.len() as u32;
                order.push(target);
                path.push((target, 0));
            }
        }
        let objects = order
            .into_iter()
            .map(|index| {
                let mut object = std::mem::take(&mut objects[index]);
                for pointer in &mut object.pointers {
                    pointer.object = numbers[pointer.object as usize];
                }
                object
            })
            .collect();
        Self { objects }
    }

    /// A value of bytes alone, all of them written.
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self { objects: vec![Object::written(bytes.to_vec())] }
    }

    pub fn objects(&self) -> &[Object] {
        &self.objects
    }

    /// The value's own bytes, an unwritten one and a pointer's zero.
    pub fn bytes(&self) -> &[u8] {
        &self.objects[0].bytes
    }

    /// The bits of a scalar, the others zero.
    pub fn scalar_bits(&self) -> u128 {
        scalar_read(self.bytes())
    }

    /// Makes every NaN among `count` floats side by side from `offset` of an object the canonical one, R-289; one that
    /// is unwritten or outside the object is none.
    pub(super) fn floats_canonicalize(&mut self, object: u32, offset: u64, scalar: Scalar, count: u64) {
        let object = &mut self.objects[object as usize];
        let size = u64::from(scalar.bytes());
        let (start, end) = (offset as usize, offset.wrapping_add(count.wrapping_mul(size)) as usize);
        let is_whole = start <= end && end <= object.bytes.len() && object.is_written(start, end);
        if is_whole {
            for bytes in object.bytes[start..end].chunks_exact_mut(size as usize) {
                scalar_write(bytes, float_canonical(scalar, scalar_read(bytes)));
            }
            return;
        }
        for start in (0..count).map(|index| offset.wrapping_add(index * size) as usize) {
            let end = start.wrapping_add(size as usize);
            if start <= end && end <= object.bytes.len() && object.is_written(start, end) {
                let bits = float_canonical(scalar, scalar_read(&object.bytes[start..end]));
                scalar_write(&mut object.bytes[start..end], bits);
            }
        }
    }

    /// The canonical encoding of R-289: equal for equal values alone, a function by the stable symbol `symbol` gives.
    pub fn encode(&self, symbol: impl Fn(Instance) -> String) -> Vec<u8> {
        let mut encoded = Vec::new();
        let number = |encoded: &mut Vec<u8>, value: u64| encoded.extend_from_slice(&value.to_le_bytes());
        number(&mut encoded, self.objects.len() as u64);
        for object in &self.objects {
            encoded.push(u8::from(object.function.is_some()));
            if let Some(function) = object.function {
                let symbol = symbol(function);
                number(&mut encoded, symbol.len() as u64);
                encoded.extend_from_slice(symbol.as_bytes());
                continue;
            }
            let runs = object.runs();
            number(&mut encoded, object.bytes.len() as u64);
            number(&mut encoded, runs.len() as u64);
            for (start, end) in runs {
                number(&mut encoded, start as u64);
                number(&mut encoded, end as u64);
                encoded.extend_from_slice(&object.bytes[start..end]);
            }
            number(&mut encoded, object.pointers.len() as u64);
            for pointer in &object.pointers {
                number(&mut encoded, pointer.offset);
                number(&mut encoded, u64::from(pointer.object));
                number(&mut encoded, pointer.target);
            }
        }
        encoded
    }
}

// ---------------------------------------------------------------------------------------- the permit for a large one
//
// While several threads evaluate, one evaluation at most holds more than `SHARED_BYTES_MAX`, COMPILER_SPEC, A large
// evaluation:
//
// 1. A batch whose workers may evaluate makes one `LargePermit`, and each worker calls `thread_enter`.
// 2. An evaluation that passes the bound calls `LargeHeld::take`, which holds the permit until its memory is freed.
// 3. Where another thread holds it, `take` gives the evaluation up: it unwinds with `EvaluationGivenUp`. salsa keeps no
//    answer of a query that unwinds, and the caller of the batch begins a revision and asks again on one thread.
//
// Nothing waits for the permit. An evaluation runs inside its constant's query, which the thread that holds the permit
// may be about to wait for, so a thread that waited here could wait for one that waits for it.

/// The most bytes an evaluation holds without the permit.
const SHARED_BYTES_MAX: u64 = 64 << 20;

/// What an evaluation that is given up unwinds with. It is no crash and prints nothing.
pub struct EvaluationGivenUp;

/// Whether other threads may ask queries beside this one.
pub(super) fn is_beside_others() -> bool {
    THREAD_PERMIT.with_borrow(|thread| thread.permit.is_some())
}

/// The permit that the workers of one batch share.
#[derive(Clone, Default)]
pub struct LargePermit(Arc<AtomicBool>);

/// The permit this thread's large evaluations need, `None` where nothing else evaluates beside it, and how many of them
/// hold it: one may stand within another, as it does on one thread.
#[derive(Default)]
struct ThreadPermit {
    permit: Option<LargePermit>,
    held_count: u32,
}

thread_local! {
    static THREAD_PERMIT: RefCell<ThreadPermit> = RefCell::default();
}

/// Puts the permit before it back when dropped.
#[must_use]
pub struct PermitScope {
    before: ThreadPermit,
}

impl LargePermit {
    /// Makes this thread's large evaluations need the permit until the scope drops.
    pub fn thread_enter(&self) -> PermitScope {
        PermitScope { before: THREAD_PERMIT.replace(ThreadPermit { permit: Some(self.clone()), held_count: 0 }) }
    }
}

impl Drop for PermitScope {
    fn drop(&mut self) {
        THREAD_PERMIT.replace(std::mem::take(&mut self.before));
    }
}

/// A large evaluation's hold on its thread's permit, dropped after the evaluation's memory.
#[derive(Debug)]
struct LargeHeld(());

impl LargeHeld {
    /// Takes the permit for this thread, or gives the evaluation up where another thread holds it.
    fn take() -> Self {
        let is_taken = THREAD_PERMIT.with_borrow_mut(|thread| {
            let is_free_now = |permit: &LargePermit| !permit.0.swap(true, Ordering::Acquire);
            let is_taken = thread.held_count > 0 || thread.permit.as_ref().is_none_or(is_free_now);
            thread.held_count += u32::from(is_taken);
            is_taken
        });
        if !is_taken {
            harness::counter!("interpret.given_up", 1);
            resume_unwind(Box::new(EvaluationGivenUp));
        }
        Self(())
    }
}

impl Drop for LargeHeld {
    fn drop(&mut self) {
        THREAD_PERMIT.with_borrow_mut(|thread| {
            thread.held_count -= 1;
            if let Some(LargePermit(is_held)) = thread.permit.as_ref().filter(|_| thread.held_count == 0) {
                is_held.store(false, Ordering::Release);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use harness::sim::{Random, Seed};

    use super::*;

    const TRAP_MEMORY: Cause = Cause::Trap(TrapKind::Memory);
    const TRAP_UNINITIALIZED: Cause = Cause::Trap(TrapKind::Uninitialized);

    fn arena() -> Arena {
        Arena::new(1 << 20)
    }

    fn no_function(_: u32) -> Instance {
        panic!("the value holds no function")
    }

    #[test]
    fn bit_ranges_equal_a_vector_of_booleans() {
        let mut random = Random::from_seed(Seed(1));
        const BITS: u64 = 200;
        let mut words = vec![0u64; (BITS as usize).div_ceil(64)];
        let mut model = vec![false; BITS as usize];
        let (mut other_words, mut other_model) = (words.clone(), model.clone());
        for _ in 0..5_000 {
            let start = random.below(BITS + 1) as usize;
            let end = start + random.below(BITS + 1 - start as u64) as usize;
            if random.below(2) == 0 {
                let set = random.below(2) == 0;
                bits_write(&mut words, start, end, set);
                model[start..end].fill(set);
            } else {
                let to = random.below(BITS + 1 - (end - start) as u64) as usize;
                bits_copy(&mut other_words, to, &words, start, end - start);
                other_model[to..to + end - start].copy_from_slice(&model[start..end]);
                bits_copy_within(&mut words, to, start..end);
                model.copy_within(start..end, to);
            }
            for (index, &bit) in model.iter().enumerate() {
                assert_eq!(bits_all_set(&words, index, index + 1), bit, "bit {index}");
            }
            for (index, &bit) in other_model.iter().enumerate() {
                assert_eq!(bits_all_set(&other_words, index, index + 1), bit, "bit {index} of the copy");
            }
            assert_eq!(bits_all_set(&words, start, end), model[start..end].iter().all(|&bit| bit));
        }
    }

    /// Whatever its size, a scalar's bytes are its low ones, least first, and reading them gives the rest as zero.
    #[test]
    fn a_scalar_of_every_size_is_its_low_bytes() {
        let bits = u128::from_le_bytes(std::array::from_fn(|index| 0xf0 + index as u8));
        for size in [1, 2, 4, 8, 16] {
            let mut bytes = [0; 16];
            scalar_write(&mut bytes[..size], bits);
            assert_eq!(bytes[..size], bits.to_le_bytes()[..size], "{size} bytes are written");
            assert_eq!(bytes[size..], [0; 16][size..], "and none past them");
            assert_eq!(scalar_read(&bytes[..size]), u128::from_le_bytes(bytes), "{size} bytes are read");
        }
    }

    #[test]
    fn an_access_outside_its_allocation_or_after_its_end_is_found() {
        let mut arena = arena();
        let storage = arena.allocate_owned(8).expect("within the budget");
        assert_eq!(arena.load(storage, 0, 4), Err(TRAP_UNINITIALIZED));
        assert_eq!(arena.store(storage, 4, 4, 7), Ok(()));
        assert_eq!(arena.load(storage, 4, 4), Ok(7));
        assert_eq!(arena.load(storage, 2, 4), Err(TRAP_UNINITIALIZED), "half of it was never written");
        for (offset, size) in [(5, 4), (8, 1), (9, 0), (u64::MAX, 1)] {
            assert_eq!(arena.load(storage, offset, size), Err(TRAP_MEMORY), "{offset} {size}");
        }
        assert_eq!(arena.load(storage.step(12).step(u64::MAX - 7), 0, 4), Ok(7), "a step back inside keeps it");
        arena.release(0, 1);
        assert_eq!(arena.load(storage, 4, 4), Err(TRAP_MEMORY));
        let next = arena.allocate_owned(8).expect("within the budget");
        assert_eq!(arena.load(storage, 4, 4), Err(TRAP_MEMORY), "the slot is used again, its id is not");
        assert_eq!(arena.load(next, 4, 4), Err(TRAP_UNINITIALIZED), "nothing of the last allocation is left");
        assert_eq!(arena.load(Register::default(), 0, 1), Err(TRAP_MEMORY), "the null address");
    }

    #[test]
    fn a_pointer_is_never_read_as_a_number() {
        let mut arena = arena();
        let target = arena.allocate(4).expect("within the budget");
        let holder = arena.allocate(24).expect("within the budget");
        assert_eq!(arena.store_pointer(holder, 8, target.step(2)), Ok(()));
        assert_eq!(arena.load_pointer(holder, 8), Ok(target.step(2)));
        assert_eq!(arena.load(holder, 8, 8), Err(TRAP_MEMORY));
        assert_eq!(arena.copy(holder, holder.step(8), 16), Ok(()));
        assert_eq!(arena.load_pointer(holder, 0), Ok(target.step(2)), "an overlapping copy moves the pointer");
        assert_eq!(arena.load_pointer(holder, 8), Err(TRAP_UNINITIALIZED), "and what lay behind it");
        assert_eq!(arena.copy(holder.step(12), holder.step(4), 8), Err(TRAP_MEMORY), "half of a pointer is no value");
        assert_eq!(arena.store(holder, 4, 1, 0), Ok(()));
        assert_eq!(arena.load(holder, 0, 4), Err(TRAP_UNINITIALIZED), "a write into a pointer drops all of it");
        assert_eq!(arena.store(holder, 0, 8, 9), Ok(()));
        assert_eq!(arena.load_pointer(holder, 0), Err(TRAP_MEMORY), "a number is no pointer");
    }

    /// The bytes, pointers and unwritten bytes of storage are what a model of one part per byte says, after any copies
    /// between two allocations or within one.
    #[test]
    fn a_copy_moves_whole_pointers_and_ends_those_it_cuts() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Part {
            Unwritten,
            Byte(u8),
            /// This byte of the pointer that begins as many bytes before it, to `target` plus a number.
            Pointer {
                index: u64,
                step: u64,
            },
        }
        const _: () = assert!(size_of::<Part>() == 24);
        const SIZE: usize = 40;
        let mut random = Random::from_seed(Seed(3));
        for _ in 0..300 {
            let mut arena = arena();
            let target = arena.allocate(64).expect("within the budget");
            let storages = [(); 2].map(|()| arena.allocate(SIZE as u64).expect("within the budget"));
            let mut models = [[Part::Unwritten; SIZE]; 2];
            // What is left of a pointer a write cuts is unwritten.
            let write = |model: &mut [Part; SIZE], start: usize, parts: &[Part]| {
                for (at, part) in model.iter_mut().enumerate() {
                    let Part::Pointer { index, .. } = *part else { continue };
                    let first = at - index as usize;
                    let is_cut = first < start + parts.len() && start < first + POINTER_BYTES as usize;
                    if is_cut && !parts.is_empty() {
                        *part = Part::Unwritten;
                    }
                }
                model[start..start + parts.len()].copy_from_slice(parts);
            };
            for _ in 0..40 {
                let [to, from] = [(); 2].map(|()| random.below(2) as usize);
                match random.below(4) {
                    0 => {
                        let start = random.below(SIZE as u64) as usize;
                        let byte = u8::try_from(random.below(256)).expect("a byte");
                        assert_eq!(arena.store(storages[to], start as u64, 1, u128::from(byte)), Ok(()));
                        write(&mut models[to], start, &[Part::Byte(byte)]);
                    }
                    1 => {
                        let start = random.below(SIZE as u64 - POINTER_BYTES + 1);
                        let step = random.below(64);
                        assert_eq!(arena.store_pointer(storages[to], start, target.step(step)), Ok(()));
                        let parts: Vec<Part> = (0..POINTER_BYTES).map(|index| Part::Pointer { index, step }).collect();
                        write(&mut models[to], start as usize, &parts);
                    }
                    _ => {
                        let length = random.below(SIZE as u64 + 1) as usize;
                        let [to_start, from_start] =
                            [(); 2].map(|()| random.below((SIZE - length) as u64 + 1) as usize);
                        let parts = models[from][from_start..from_start + length].to_vec();
                        let holds_a_part = parts.iter().enumerate().any(|(at, part)| {
                            let Part::Pointer { index, .. } = *part else { return false };
                            (at as u64) < index || at as u64 - index + POINTER_BYTES > length as u64
                        });
                        let copied = arena.copy(
                            storages[to].step(to_start as u64),
                            storages[from].step(from_start as u64),
                            length as u64,
                        );
                        assert_eq!(copied, if holds_a_part { Err(TRAP_MEMORY) } else { Ok(()) });
                        if !holds_a_part {
                            write(&mut models[to], to_start, &parts);
                        }
                    }
                }
                for (&storage, model) in storages.iter().zip(&models) {
                    for (at, part) in model.iter().enumerate() {
                        let read = arena.load(storage, at as u64, 1);
                        match *part {
                            Part::Unwritten => assert_eq!(read, Err(TRAP_UNINITIALIZED), "byte {at}"),
                            Part::Byte(byte) => assert_eq!(read, Ok(u128::from(byte)), "byte {at}"),
                            Part::Pointer { index: 0, step } => {
                                assert_eq!(arena.load_pointer(storage, at as u64), Ok(target.step(step)), "at {at}");
                            }
                            Part::Pointer { .. } => assert_eq!(read, Err(TRAP_MEMORY), "byte {at}"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn live_bytes_come_back_and_stop_at_the_budget() {
        let mut arena = Arena::new(4 * ALLOCATION_COST);
        arena.allocate_owned(ALLOCATION_COST).expect("within the budget");
        assert_eq!(arena.allocate(1).err(), None, "half of the budget is left for its cost and byte");
        assert_eq!(arena.allocate(ALLOCATION_COST).err(), Some(Cause::Exceeded(Budget::Bytes)));
        assert_eq!(arena.allocate(u64::MAX).err(), Some(Cause::Exceeded(Budget::Bytes)));
        let live = arena.live;
        arena.release(0, 1);
        assert_eq!((arena.live, arena.peak), (live - 2 * ALLOCATION_COST, live));
    }

    #[test]
    fn a_slot_ends_with_its_last_id() {
        let mut arena = arena();
        let first = arena.allocate_owned(4).expect("within the budget");
        arena.allocations[0].id = u32::MAX - 1;
        arena.release(0, 1);
        let last = arena.allocate_owned(4).expect("within the budget");
        assert_eq!((last.handle().slot(), last.handle().id()), (0, u32::MAX));
        arena.release(0, 1);
        let next = arena.allocate_owned(4).expect("within the budget");
        assert_eq!((next.handle().slot(), next.handle().id()), (1, 1));
        for ended in [first, last, Register::default()] {
            assert_eq!(arena.load(ended, 0, 1), Err(TRAP_MEMORY));
        }
    }

    #[test]
    fn a_value_is_the_same_whatever_held_it_and_goes_back() {
        let build = |padding: u64, order: [usize; 2]| {
            let mut arena = arena();
            for _ in 0..padding {
                arena.allocate(3).expect("within the budget");
            }
            let mut storage = [Register::default(); 2];
            for index in order {
                storage[index] = arena.allocate(16).expect("within the budget");
            }
            let [first, second] = storage;
            arena.store(first, 0, 1, 7).expect("inside");
            arena.store_pointer(first, 8, second.step(4)).expect("inside");
            arena.store_pointer(second, 0, first).expect("inside");
            let parts = [(Class::Pointer, first), (Class::Scalar(2), Register(513))];
            arena.value_read(&parts, 1 << 10, false, no_function).expect("alive").expect("small")
        };
        let value = build(0, [0, 1]);
        assert_eq!(value, build(3, [1, 0]));
        assert_eq!(value.objects().len(), 3);
        assert_eq!(value.bytes()[16..18], [1, 2]);
        assert!(!value.objects()[1].is_written(1, 2), "padding stays unwritten");
        let mut arena = arena();
        let written = arena.value_write(&value, false, || panic!("no function")).expect("within the budget");
        let parts = [(Class::Aggregate(value.bytes().len() as u64), written)];
        assert_eq!(arena.value_read(&parts, 1 << 10, false, no_function), Ok(Some(value)));
        let parts = [(Class::Aggregate(18), written)];
        assert_eq!(arena.value_read(&parts, 40, false, no_function), Ok(None), "past the limit");
    }

    #[test]
    fn a_value_reaching_ended_storage_is_refused() {
        let mut arena = arena();
        let holder = arena.allocate(8).expect("within the budget");
        let ended = arena.allocate_owned(1).expect("within the budget");
        arena.store_pointer(holder, 0, ended).expect("inside");
        arena.release(0, 1);
        assert_eq!(
            arena.value_read(&[(Class::Pointer, holder)], 1 << 10, false, no_function),
            Err(Cause::Dangling(None))
        );
        assert_eq!(
            arena.value_read(&[(Class::Pointer, ended)], 1 << 10, false, no_function),
            Err(Cause::Dangling(None))
        );
        let nothing = Pointer { offset: 0, target: 0, object: 1 };
        let expected = Object { pointers: vec![nothing], ..Object::written(vec![0; 8]) };
        let read = arena.value_read(&[(Class::Pointer, ended)], 1 << 10, true, no_function);
        assert_eq!(read, Ok(Some(Value::new(vec![expected, Object::default()]))));
    }

    #[test]
    fn encodings_differ_where_values_do() {
        let symbol = |_: Instance| String::new();
        let written = Value::of_bytes(&[0, 1]);
        let mut half = Object::written(vec![0, 1]);
        half.mark(0, 1, false);
        let half = Value::new(vec![half]);
        assert_eq!(written.bytes(), half.bytes());
        assert_ne!(written.encode(symbol), half.encode(symbol), "an unwritten byte is not a zero one");
        let pointer = |target| Pointer { offset: 0, target, object: 1 };
        let holder = |target| Object { pointers: vec![pointer(target)], ..Object::written(vec![0; 8]) };
        let graph = |target| Value::new(vec![holder(target), Object::written(vec![1, 2])]).encode(symbol);
        assert_ne!(graph(0), graph(1));
        assert_eq!(graph(1), graph(1));
    }

    /// Whether another worker of the permit's batch takes it: a scope of its own holds nothing yet, as a thread's does.
    fn is_free_elsewhere(permit: &LargePermit) -> bool {
        let _scope = permit.thread_enter();
        match catch_unwind(LargeHeld::take) {
            Ok(_held) => true,
            Err(payload) => {
                assert!(payload.is::<EvaluationGivenUp>());
                false
            }
        }
    }

    #[test]
    fn one_thread_holds_the_permit_until_its_last_evaluation_ends() {
        let permit = LargePermit::default();
        let _scope = permit.thread_enter();
        let outer = LargeHeld::take();
        let within = LargeHeld::take();
        assert!(!is_free_elsewhere(&permit));
        drop(within);
        assert!(!is_free_elsewhere(&permit));
        drop(outer);
        assert!(is_free_elsewhere(&permit));
    }

    #[test]
    fn a_thread_of_no_batch_needs_no_permit() {
        let permit = LargePermit::default();
        let _held = LargeHeld::take();
        assert!(is_free_elsewhere(&permit));
    }
}
