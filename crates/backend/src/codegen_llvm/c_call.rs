//! Calls between nya and C. A C value is one or more LLVM values, or the address of its bytes: clang decides which for
//! each target, R-303, and `c_import.rs` holds its answers. This file moves the bytes accordingly.
//!
//! nya calls C, `call_c_write`:
//!
//! 1. `result_slot_add` makes the stack slot for a result that C writes to memory.
//! 2. `value_to_c` turns each nya argument into the LLVM values C takes for it.
//! 3. `ModuleWriter::call_c` calls the C function.
//! 4. `value_from_c` turns what C returned into the nya value, or `value_in_place` reads it from the slot of step 1.
//!
//! C calls nya, R-058: `c_wrapper_write` writes a C function around the nya function.
//!
//! 1. `c_caller_context` finds the context of the thread.
//! 2. `nya_result_address` picks where the nya function writes a result it returns through memory.
//! 3. `nya_arguments_read` turns the C parameters into nya arguments, each by `value_from_c`.
//! 4. The wrapper calls the nya function.
//! 5. `nya_result_return` or `nya_result_in_memory_return` gives the result to C, in LLVM values by `value_to_c`.

use nya_native::c_abi::{Part, Passing, PassingKind};
use nya_native::{CCallee, NativeError, Predicate, ValueId};

use super::{LlvmFunction, PartWriter, VectorTail, invalid, is_returned_by_address, value_type};
use crate::c_import::{CSignatureView, part_type};
use crate::ir::frame::{FrameSlot, Held};
use crate::ir::{Instruction, IrFunction, Layout, Type};

/// A C parameter or result: its nya type and how clang passes it. `slot` is where a call keeps it where it crosses in
/// memory, `None` in the function C calls, which has no frame.
#[derive(Clone, Copy)]
struct CValue<'part> {
    /// The function whose layouts `nya_type` names.
    function: &'part IrFunction,
    nya_type: Type,
    passing: Passing,
    /// The LLVM values that carry it, none where C passes an address or nothing.
    parts: &'part [Part],
    slot: Option<FrameSlot>,
}

/// The context a function that C calls runs with, and what the thread's word held before it, which it holds again once
/// the function returned; `None` in a program that names no `context`.
struct CCallerContext {
    passed: ValueId,
    held: Option<ValueId>,
}

impl<'part> CValue<'part> {
    fn new(function: &'part IrFunction, nya_type: Type, signature: &CSignatureView<'part>, passing: Passing) -> Self {
        Self { function, nya_type, passing, parts: signature.parts(passing), slot: None }
    }

    /// The same value in the frame of the function that calls C.
    fn in_slot(self, slot: Option<FrameSlot>) -> Self {
        Self { slot, ..self }
    }

    fn is_passed_by_address(&self) -> bool {
        self.passing.kind == PassingKind::Indirect
    }

    fn is_aggregate(&self) -> bool {
        self.nya_type.as_layout().is_some()
    }

    /// Whether C passes a scalar or vector as the one LLVM value nya has for it, so no byte moves.
    fn is_same_llvm_value(&self) -> bool {
        let [part] = self.parts else { return false };
        !self.is_aggregate()
            && part.offset_bytes == 0
            && part.count == 0
            && part_type(part) == value_type(self.nya_type)
    }

    /// Whether C can read an aggregate where nya holds it. A copy is needed where C may write to the bytes, where they
    /// are aligned too little, and where a register read whole reaches past the last of them.
    fn is_readable_in_place(&self, layout: &Layout) -> bool {
        if self.is_passed_by_address() {
            // `byval`: the call itself copies the bytes.
            return self.passing.is_by_value && self.passing.align_bytes <= layout.align;
        }
        self.parts.iter().all(|part| part_end(part) <= layout.size)
    }

    fn size_align(&self) -> Result<(u64, u32), NativeError> {
        self.function.size_align(self.nya_type).ok_or_else(|| invalid("a C value without a size"))
    }
}

/// Memory that holds a value, and its alignment.
#[derive(Clone, Copy)]
struct Memory {
    address: ValueId,
    align: u32,
}

/// The offset after the last byte a part's LLVM value reads or writes.
fn part_end(part: &Part) -> u64 {
    let scalars = u64::from(part.lanes.max(1)) * u64::from(part.count.max(1));
    part.offset_bytes + scalars * u64::from(part.bits / 8)
}

/// The alignment of a part in a value aligned to `value_align`.
fn part_align(part: &Part, value_align: u32) -> u32 {
    if part.offset_bytes == 0 {
        return value_align;
    }
    value_align.min(1 << part.offset_bytes.trailing_zeros().min(31))
}

impl<'part> PartWriter<'part, '_, '_> {
    // ----------------------------------------------------------------------------------------------- nya calls C

    /// Writes a `call_c` or `call_c_variadic`; the module's header lists the steps.
    pub(super) fn call_c_write(
        &mut self,
        caller: &LlvmFunction<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<Option<ValueId>, NativeError> {
        let function = caller.source;
        let call = function.c_call(instruction).ok_or_else(|| invalid("a C call without arguments"))?;
        let ordered = self.ordered;
        let signature = ordered.c_signatures.call(caller.index, index);
        let signature = signature.ok_or_else(|| invalid("a C call clang did not classify"))?;
        let result = CValue::new(function, instruction.type_word, &signature, signature.result);
        let result = result.in_slot(caller.frame.slot_of(index, Held::Own));
        let callee = caller.operand(call.callee)?.value;

        let mut c_arguments = std::mem::take(&mut self.passed);
        c_arguments.clear();
        let result_slot = self.result_slot_add(&result)?;
        c_arguments.extend(result_slot);
        for (position, (argument, passing)) in (0..).zip(call.arguments.iter().zip(signature.parameters)) {
            let argument = caller.operand(*argument)?;
            let parameter = CValue::new(function, argument.value_type, &signature, *passing);
            let parameter = parameter.in_slot(caller.frame.slot_of(index, Held::Argument(position)));
            self.value_to_c(&parameter, argument.value, &mut c_arguments)?;
        }
        let mut returned = std::mem::take(&mut self.c_values);
        returned.clear();
        self.writer.call_c(CCallee { address: callee, prototype: signature.prototype }, &c_arguments, &mut returned)?;
        self.passed = c_arguments;
        let value = match result_slot {
            Some(slot) => self.value_in_place(&result, slot).map(Some),
            None => self.value_from_c(&result, &returned),
        };
        self.c_values = returned;
        value
    }

    /// The slot C writes the result to, where it returns the result through memory.
    fn result_slot_add(&mut self, result: &CValue<'_>) -> Result<Option<ValueId>, NativeError> {
        if !result.is_passed_by_address() {
            return Ok(None);
        }
        let slot = self.c_slot_add(result)?;
        Ok(Some(slot.address))
    }

    /// Appends the LLVM values by which C takes or gets back `value` to `llvm_values`: the value itself, the address of
    /// its bytes, or one value for each part.
    fn value_to_c(
        &mut self,
        c_value: &CValue<'_>,
        value: ValueId,
        llvm_values: &mut Vec<ValueId>,
    ) -> Result<(), NativeError> {
        if c_value.passing.kind == PassingKind::Ignore {
            return Ok(());
        }
        if c_value.is_same_llvm_value() {
            llvm_values.push(value);
            return Ok(());
        }
        let memory = self.value_in_memory(c_value, value)?;
        if c_value.is_passed_by_address() {
            llvm_values.push(memory.address);
            return Ok(());
        }
        for part in c_value.parts {
            let part_address = self.writer.offset_address(memory.address, part.offset_bytes)?;
            let align = part_align(part, memory.align);
            llvm_values.push(self.writer.load_array(part_type(part), part.count, part_address, align)?);
        }
        Ok(())
    }

    /// Memory C can read `value` from: the aggregate's own bytes, or a slot the value is written to.
    fn value_in_memory(&mut self, c_value: &CValue<'_>, value: ValueId) -> Result<Memory, NativeError> {
        let Some(layout) = c_value.function.layout(c_value.nya_type) else {
            let slot = self.c_slot_add(c_value)?;
            self.value_store(c_value.nya_type, value, slot.address, VectorTail::Zeroed)?;
            return Ok(slot);
        };
        if c_value.is_readable_in_place(layout) {
            return Ok(Memory { address: value, align: layout.align });
        }
        let slot = self.c_slot_add(c_value)?;
        self.memory_copy(slot.address, value, layout.size, layout.align)?;
        Ok(slot)
    }

    /// A stack slot for a C value, large enough for registers that are read or written whole.
    fn c_slot_add(&mut self, c_value: &CValue<'_>) -> Result<Memory, NativeError> {
        if let Some(slot) = c_value.slot {
            return Ok(Memory { address: self.slot_address(slot)?, align: slot.align });
        }
        // A scalar of a register's size has no slot: every target of R-012 passes it as itself.
        let slot = c_value.function.c_slot(c_value.nya_type);
        let slot = slot.ok_or_else(|| invalid("a scalar that C does not pass as itself"))?;
        let address = self.writer.stack_slot(slot.size, slot.align)?;
        Ok(Memory { address, align: slot.align })
    }

    // ------------------------------------------------------------------------------------- from C to a nya value

    /// The nya value of what C passed or returned, an aggregate as the address of its bytes; `None` for `void`.
    fn value_from_c(&mut self, c_value: &CValue<'_>, llvm_values: &[ValueId]) -> Result<Option<ValueId>, NativeError> {
        if c_value.nya_type.is_void() {
            return Ok(None);
        }
        if c_value.is_same_llvm_value() {
            return Ok(llvm_values.first().copied());
        }
        let address = if c_value.is_passed_by_address() {
            let c_address = *llvm_values.first().ok_or_else(|| invalid("an address C did not pass"))?;
            self.aligned_address(c_value, c_address)?
        } else {
            self.parts_store(c_value, llvm_values)?
        };
        self.value_in_place(c_value, address).map(Some)
    }

    /// The nya value whose bytes lie at `address`, aligned as nya aligns them.
    fn value_in_place(&mut self, c_value: &CValue<'_>, address: ValueId) -> Result<ValueId, NativeError> {
        if c_value.is_aggregate() {
            return Ok(address);
        }
        self.value_load(c_value.nya_type, address)
    }

    /// `c_address`, or the address of a copy where C aligns the bytes less than nya's type.
    fn aligned_address(&mut self, c_value: &CValue<'_>, c_address: ValueId) -> Result<ValueId, NativeError> {
        let c_align = c_value.passing.align_bytes;
        let (size, nya_align) = c_value.size_align()?;
        if nya_align <= c_align {
            return Ok(c_address);
        }
        let slot = self.c_slot_add(c_value)?;
        self.memory_copy(slot.address, c_address, size, c_align)?;
        Ok(slot.address)
    }

    /// Stores the LLVM values of a C value's parts, each at its offset, and gives the address of the whole.
    fn parts_store(&mut self, c_value: &CValue<'_>, llvm_values: &[ValueId]) -> Result<ValueId, NativeError> {
        let slot = self.c_slot_add(c_value)?;
        for (part, llvm_value) in c_value.parts.iter().zip(llvm_values) {
            let part_address = self.writer.offset_address(slot.address, part.offset_bytes)?;
            self.writer.store(*llvm_value, part_address, part_align(part, slot.align))?;
        }
        Ok(slot.address)
    }

    // ----------------------------------------------------------------------------------------------- C calls nya

    /// Writes the C function around the module's function `index`, if C calls that one; the module's header lists the
    /// steps.
    pub(super) fn c_wrapper_write(&mut self, index: u32, function: &'part IrFunction) -> Result<(), NativeError> {
        let Some(c_symbol) = function.c_symbol else { return Ok(()) };
        let ordered = self.ordered;
        let signature = ordered.c_signatures.wrapper(index);
        let signature = signature.ok_or_else(|| invalid("a function C calls that clang did not classify"))?;
        let result = CValue::new(function, function.result, &signature, signature.result);
        let wrapper = self.c_function_declare(c_symbol, Some(signature.prototype))?;
        let nya_function = self.definition_declared(function)?;

        self.writer.function_body_begin(wrapper)?;
        let context = self.c_caller_context()?;
        let result_address = self.nya_result_address(&result)?;
        let mut nya_arguments = std::mem::take(&mut self.passed);
        nya_arguments.clear();
        nya_arguments.push(context.passed);
        nya_arguments.extend(result_address);
        self.nya_arguments_read(function, &signature, &mut nya_arguments)?;
        let returned = self.writer.call(nya_function, &nya_arguments)?;
        self.passed = nya_arguments;
        if let Some(held) = context.held {
            self.thread_context_set(held)?;
        }
        match result_address {
            Some(address) => self.nya_result_in_memory_return(&result, address),
            None => self.nya_result_return(&result, returned),
        }
    }

    /// The context of the thread that C calls nya on, R-227: its own, or on a thread that has none a new one for this
    /// call alone.
    fn c_caller_context(&mut self) -> Result<CCallerContext, NativeError> {
        if self.module.symbols.context.is_none() {
            return Ok(CCallerContext { passed: self.context_start()?, held: None });
        }
        let held = self.thread_context()?;
        let none = self.writer.pointer_null()?;
        let has_none = self.writer.compare(Predicate::Equal, held, none)?;
        let [without_context, with_context] = [self.writer.block_create()?, self.writer.block_create()?];
        self.writer.branch(has_none, without_context, with_context)?;
        self.writer.block_begin(without_context)?;
        self.context_start()?;
        self.writer.jump(with_context)?;
        self.writer.block_begin(with_context)?;
        Ok(CCallerContext { passed: self.thread_context()?, held: Some(held) })
    }

    /// Where the nya function writes a result it returns through memory: the address C passed for it, where that is
    /// aligned enough, or a slot.
    fn nya_result_address(&mut self, result: &CValue<'_>) -> Result<Option<ValueId>, NativeError> {
        if !is_returned_by_address(result.nya_type) {
            return Ok(None);
        }
        if is_written_where_c_reads(result)? {
            return self.writer.parameter(0).map(Some);
        }
        let slot = self.c_slot_add(result)?;
        Ok(Some(slot.address))
    }

    /// Appends the nya arguments that the wrapper's C parameters hold to `nya_arguments`.
    fn nya_arguments_read(
        &mut self,
        function: &'part IrFunction,
        signature: &CSignatureView<'part>,
        nya_arguments: &mut Vec<ValueId>,
    ) -> Result<(), NativeError> {
        // The address C passes for the result comes first.
        let mut next_index = u32::from(signature.result.kind == PassingKind::Indirect);
        let mut llvm_values = std::mem::take(&mut self.c_values);
        for (type_word, passing) in function.parameters().iter().zip(signature.parameters) {
            let parameter = CValue::new(function, Type(*type_word), signature, *passing);
            let count = if parameter.is_passed_by_address() { 1 } else { parameter.parts.len() as u32 };
            llvm_values.clear();
            for index in next_index..next_index + count {
                llvm_values.push(self.writer.parameter(index)?);
            }
            next_index += count;
            let value = self.value_from_c(&parameter, &llvm_values)?;
            let value = value.ok_or_else(|| invalid("a parameter without a value"))?;
            nya_arguments.push(self.value_widen_for_convention(value, parameter.nya_type)?);
        }
        self.c_values = llvm_values;
        Ok(())
    }

    /// Returns a result to C that the nya function returned as an LLVM value, or none for `void`.
    fn nya_result_return(&mut self, result: &CValue<'_>, returned: Option<ValueId>) -> Result<(), NativeError> {
        let Some(returned) = returned else { return self.writer.return_values(&[]) };
        let value = self.value_narrow_from_convention(returned, result.nya_type)?;
        if result.is_passed_by_address() {
            let c_address = self.writer.parameter(0)?;
            self.writer.store(value, c_address, result.passing.align_bytes)?;
            return self.writer.return_values(&[]);
        }
        self.c_result_return(result, value)
    }

    /// Returns a result to C that the nya function wrote to `address`.
    fn nya_result_in_memory_return(&mut self, result: &CValue<'_>, address: ValueId) -> Result<(), NativeError> {
        if result.is_passed_by_address() {
            if !is_written_where_c_reads(result)? {
                let c_address = self.writer.parameter(0)?;
                let (size, _) = result.size_align()?;
                self.memory_copy(c_address, address, size, result.passing.align_bytes)?;
            }
            return self.writer.return_values(&[]);
        }
        let value = self.value_in_place(result, address)?;
        self.c_result_return(result, value)
    }

    fn c_result_return(&mut self, result: &CValue<'_>, value: ValueId) -> Result<(), NativeError> {
        let mut llvm_values = std::mem::take(&mut self.c_values);
        llvm_values.clear();
        self.value_to_c(result, value, &mut llvm_values)?;
        self.writer.return_values(&llvm_values)?;
        self.c_values = llvm_values;
        Ok(())
    }
}

/// Whether the nya function writes its result straight to the address C passed for it.
fn is_written_where_c_reads(result: &CValue<'_>) -> Result<bool, NativeError> {
    let (_, nya_align) = result.size_align()?;
    Ok(result.is_passed_by_address() && nya_align <= result.passing.align_bytes)
}
