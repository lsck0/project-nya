//! Values crossing to and from C, R-303: a C call, and the function by C's convention around each nya function C calls,
//! R-058. How each value crosses is clang's answer, `c_import.rs`; here its bytes move, through a stack slot wherever
//! the LLVM values that carry them are not the value itself.

use nya_native::c_abi::{Part, Passing, PassingKind};
use nya_native::{NativeError, ValueId};

use super::{Body, PartWriter, invalid, is_result_addressed, value_type};
use crate::c_import::{CSignatureView, part_type};
use crate::ir::{Instruction, IrFunction, Layout, Type};

/// One value's way to or from C: its type in `function` and the parts clang passes it in.
#[derive(Clone, Copy)]
struct Crossing<'part> {
    function: &'part IrFunction,
    value_type: Type,
    passing: Passing,
    parts: &'part [Part],
}

impl Crossing<'_> {
    /// Whether one LLVM value carries a scalar or vector as the IR's value of it is.
    fn is_whole(&self) -> bool {
        let [part] = self.parts else { return false };
        self.passing.kind == PassingKind::Direct
            && self.value_type.as_layout().is_none()
            && part.offset_bytes == 0
            && part.count == 0
            && part_type(part) == value_type(self.value_type)
    }

    /// Whether C may read an aggregate where nya holds it, no copy of it needed.
    fn is_read_in_place(&self, layout: &Layout) -> bool {
        if self.passing.kind == PassingKind::Indirect {
            // The call itself copies the bytes, by the alignment the attribute states.
            return self.passing.is_by_value && self.passing.align_bytes <= layout.align;
        }
        self.parts.iter().all(|part| part_end(part) <= layout.size)
    }
}

/// An address and the alignment known of it.
#[derive(Clone, Copy)]
struct Place {
    address: ValueId,
    align: u32,
}

/// The bytes a part's LLVM value reads or writes, from the value's first byte to the part's last.
fn part_end(part: &Part) -> u64 {
    let lanes = u64::from(part.lanes.max(1)) * u64::from(part.count.max(1));
    part.offset_bytes + lanes * u64::from(part.bits / 8)
}

/// The alignment a part has in a value aligned by `align`.
fn part_align(part: &Part, align: u32) -> u32 {
    if part.offset_bytes == 0 {
        return align;
    }
    align.min(1 << part.offset_bytes.trailing_zeros().min(31))
}

impl<'part> PartWriter<'part, '_, '_> {
    /// A `call_c` or `call_c_variadic` by the signature clang classified.
    pub(super) fn c_call_write(
        &mut self,
        body: &Body<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<Option<ValueId>, NativeError> {
        let [callee, _] = instruction.operands;
        let function = body.function;
        let ordered = self.ordered;
        let call = function.c_call(instruction).ok_or_else(|| invalid("a C call without arguments"))?;
        let signature = ordered.c_signatures.call(body.index, index);
        let signature = signature.ok_or_else(|| invalid("a C call unclassified"))?;
        let result = result_crossing(function, instruction.type_word, &signature);

        let mut passed = Vec::with_capacity(signature.prototype.parameters.len());
        if result.passing.kind == PassingKind::Indirect {
            passed.push(self.c_slot(&result)?.address);
        }
        for (argument, passing) in call.arguments.iter().zip(signature.parameters) {
            let (value, value_type) = body.operand(*argument)?;
            let crossing = Crossing { function, value_type, passing: *passing, parts: signature.parts(*passing) };
            self.c_enter(&crossing, value, &mut passed)?;
        }
        let (callee, _) = body.operand(callee)?;
        let returned = self.writer.call_c(callee, signature.prototype, &passed)?;

        if result.passing.kind == PassingKind::Indirect {
            return self.c_leave(&result, &passed[..1]);
        }
        self.c_leave(&result, &returned)
    }

    // --------------------------------------------------------------------------------------------- one value

    /// A slot for a value and what a register read or written whole reaches past it.
    fn c_slot(&mut self, crossing: &Crossing<'_>) -> Result<Place, NativeError> {
        // Only a target whose clang takes a register-sized scalar apart has none here: no target of R-012 does.
        let slot = crossing.function.c_slot(crossing.value_type);
        let slot = slot.ok_or_else(|| invalid("a scalar that C does not pass as itself"))?;
        Ok(Place { address: self.writer.stack_slot(slot.size, slot.align)?, align: slot.align })
    }

    /// Gives `arguments` the LLVM values that carry `value`, an aggregate its address, to C.
    fn c_enter(
        &mut self,
        crossing: &Crossing<'_>,
        value: ValueId,
        arguments: &mut Vec<ValueId>,
    ) -> Result<(), NativeError> {
        if crossing.passing.kind == PassingKind::Ignore {
            return Ok(());
        }
        if crossing.is_whole() {
            arguments.push(value);
            return Ok(());
        }
        let place = self.c_enter_place(crossing, value)?;
        if crossing.passing.kind == PassingKind::Indirect {
            arguments.push(place.address);
            return Ok(());
        }
        for part in crossing.parts {
            let address = self.writer.offset_address(place.address, part.offset_bytes)?;
            let align = part_align(part, place.align);
            arguments.push(self.writer.load_array(part_type(part), part.count, address, align)?);
        }
        Ok(())
    }

    /// Where C, or the registers it takes, reads `value` from memory.
    fn c_enter_place(&mut self, crossing: &Crossing<'_>, value: ValueId) -> Result<Place, NativeError> {
        let Some(layout) = crossing.function.layout(crossing.value_type) else {
            let slot = self.c_slot(crossing)?;
            self.place_store(crossing.value_type, value, slot.address, false)?;
            return Ok(slot);
        };
        if crossing.is_read_in_place(layout) {
            return Ok(Place { address: value, align: layout.align });
        }
        let slot = self.c_slot(crossing)?;
        self.memory_copy(slot.address, value, layout.size, layout.align)?;
        Ok(slot)
    }

    /// The value that `carried` brings from C, an aggregate's its address; `None` for `void`.
    fn c_leave(&mut self, crossing: &Crossing<'_>, carried: &[ValueId]) -> Result<Option<ValueId>, NativeError> {
        if crossing.value_type.is_void() {
            return Ok(None);
        }
        if crossing.is_whole() {
            return Ok(carried.first().copied());
        }
        let address = match crossing.passing.kind {
            PassingKind::Indirect => self.c_leave_address(crossing, carried)?,
            PassingKind::Direct | PassingKind::Ignore => self.c_leave_parts(crossing, carried)?,
        };
        if crossing.value_type.as_layout().is_some() {
            return Ok(Some(address));
        }
        self.place_load(crossing.value_type, address).map(Some)
    }

    /// The address C gave, or that of a copy where it is aligned by less than nya reads the value by.
    fn c_leave_address(&mut self, crossing: &Crossing<'_>, carried: &[ValueId]) -> Result<ValueId, NativeError> {
        let given = *carried.first().ok_or_else(|| invalid("an address C did not pass"))?;
        let given_align = crossing.passing.align_bytes;
        let Some(layout) = crossing.function.layout(crossing.value_type) else { return Ok(given) };
        if layout.align <= given_align {
            return Ok(given);
        }
        let slot = self.c_slot(crossing)?;
        self.memory_copy(slot.address, given, layout.size, given_align)?;
        Ok(slot.address)
    }

    fn c_leave_parts(&mut self, crossing: &Crossing<'_>, carried: &[ValueId]) -> Result<ValueId, NativeError> {
        let slot = self.c_slot(crossing)?;
        for (part, value) in crossing.parts.iter().zip(carried) {
            let address = self.writer.offset_address(slot.address, part.offset_bytes)?;
            self.writer.store(*value, address, part_align(part, slot.align))?;
        }
        Ok(slot.address)
    }

    // ----------------------------------------------------------------------------------- a function C calls

    /// The function C calls the module's function `index` by, R-058: it builds the context, calls the nya function with
    /// C's arguments and gives its result back.
    pub(super) fn c_export_write(&mut self, index: u32, function: &'part IrFunction) -> Result<(), NativeError> {
        let Some(c_symbol) = function.c_symbol else { return Ok(()) };
        let ordered = self.ordered;
        let signature = ordered.c_signatures.export(index);
        let signature = signature.ok_or_else(|| invalid("a function C calls unclassified"))?;
        let result = result_crossing(function, function.result, &signature);
        let c_function = self.c_function_declare(c_symbol, Some(signature.prototype))?;
        let nya_function = self.nya_function_declare(function.symbol, &Self::signature(function))?;

        self.writer.body_begin(c_function)?;
        // temporary(empty_context): until P5
        let context = self.writer.stack_slot(0, 8)?;
        let result_address = self.c_export_result_address(&result)?;
        let mut passed = vec![context];
        passed.extend(result_address);
        self.c_export_parameters(function, &signature, &mut passed)?;
        let returned = self.writer.call(nya_function, &passed)?;
        self.c_export_return(&result, returned, result_address)
    }

    /// Where the nya function writes a result it gives by address: C's own place where that is aligned enough.
    fn c_export_result_address(&mut self, result: &Crossing<'_>) -> Result<Option<ValueId>, NativeError> {
        if !is_result_addressed(result.value_type) {
            return Ok(None);
        }
        let (_, align) = result_size_align(result)?;
        if result.passing.kind == PassingKind::Indirect && align <= result.passing.align_bytes {
            return self.writer.parameter(0).map(Some);
        }
        let slot = self.c_slot(result)?;
        Ok(Some(slot.address))
    }

    /// Gives `passed` the nya function's arguments, read from C's parameters.
    fn c_export_parameters(
        &mut self,
        function: &'part IrFunction,
        signature: &CSignatureView<'part>,
        passed: &mut Vec<ValueId>,
    ) -> Result<(), NativeError> {
        let mut next = u32::from(signature.result.kind == PassingKind::Indirect);
        for (parameter, passing) in function.parameters().iter().zip(signature.parameters) {
            let value_type = Type(*parameter);
            let crossing = Crossing { function, value_type, passing: *passing, parts: signature.parts(*passing) };
            let count = if passing.kind == PassingKind::Indirect { 1 } else { crossing.parts.len() as u32 };
            let mut carried = Vec::with_capacity(count as usize);
            for index in next..next + count {
                carried.push(self.writer.parameter(index)?);
            }
            next += count;
            let value = self.c_leave(&crossing, &carried)?;
            let value = value.ok_or_else(|| invalid("a parameter of no value"))?;
            passed.push(self.prototype_enter(value, value_type)?);
        }
        Ok(())
    }

    /// Returns to C what the nya function `returned` or wrote to `result_address`.
    fn c_export_return(
        &mut self,
        result: &Crossing<'_>,
        returned: Option<ValueId>,
        result_address: Option<ValueId>,
    ) -> Result<(), NativeError> {
        if result.passing.kind == PassingKind::Indirect {
            self.c_result_store(result, returned, result_address)?;
            return self.writer.return_values(&[]);
        }
        let value = match (returned, result_address) {
            (Some(returned), _) => Some(self.prototype_leave(returned, result.value_type)?),
            (None, Some(address)) if result.value_type.as_layout().is_some() => Some(address),
            (None, Some(address)) => Some(self.place_load(result.value_type, address)?),
            (None, None) => None,
        };
        let mut carried = Vec::new();
        if let Some(value) = value {
            self.c_enter(result, value, &mut carried)?;
        }
        self.writer.return_values(&carried)
    }

    /// Writes the nya function's result to the place C gave, unless the nya function did.
    fn c_result_store(
        &mut self,
        result: &Crossing<'_>,
        returned: Option<ValueId>,
        result_address: Option<ValueId>,
    ) -> Result<(), NativeError> {
        let c_place = self.writer.parameter(0)?;
        let c_align = result.passing.align_bytes;
        if let Some(returned) = returned {
            return self.writer.store(returned, c_place, c_align);
        }
        let (size, align) = result_size_align(result)?;
        if align <= c_align {
            return Ok(());
        }
        let address = result_address.ok_or_else(|| invalid("a result nowhere"))?;
        self.memory_copy(c_place, address, size, c_align)
    }
}

fn result_crossing<'part>(
    function: &'part IrFunction,
    value_type: Type,
    signature: &CSignatureView<'part>,
) -> Crossing<'part> {
    Crossing { function, value_type, passing: signature.result, parts: signature.parts(signature.result) }
}

fn result_size_align(result: &Crossing<'_>) -> Result<(u64, u32), NativeError> {
    result.function.size_align(result.value_type).ok_or_else(|| invalid("a result without a size"))
}
