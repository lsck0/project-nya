//! How clang passes C signatures on one target, R-303: the caller describes its signatures over flat tables of types,
//! and the C++ shim `c_abi.cpp` rebuilds them in clang, holds clang's layouts to the caller's and copies clang's own
//! classification out. Neither side knows a rule of any ABI. No file is read, so a simulated run needs none.

use std::ffi::{CString, c_char};
use std::ops::Range;

use crate::NativeError;
pub use crate::clang::NONE;
use crate::clang::Slice;
use crate::reserve::unanswered_take;
use crate::target::Architecture;

/// The largest type described, far past any C object and small enough that its bits count in a `u64`.
const C_TYPE_BYTES_MAX: u64 = 1 << 48;

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum CTypeKind {
    Void,
    Bool,
    Unsigned,
    Signed,
    /// Of 16 bits C's `_Float16`, an error where clang has none.
    Float,
    LongDouble,
    Pointer,
    /// `count` lanes of the number type `first`, clang's `vector_size`.
    Vector,
    /// `count` rows of `CSignatures::fields` from `first`.
    Record,
    /// Likewise, each field at 0.
    Union,
    /// A record C declares with what no row here says and a call depends on, though the layout is another record's: an
    /// array without elements, an unnamed bit-field, `packed` or `transparent_union`. Always an error, never the other
    /// record's classification; whoever fills the tables from C has to give it this kind.
    Undescribed,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CType {
    pub kind: CTypeKind,
    pub align_bytes: u32,
    pub size_bytes: u64,
    pub first: u32,
    pub count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CField {
    pub offset_bits: u64,
    /// A type of an earlier row than its record.
    pub type_id: u32,
    /// 0 for one value, else the length of a C array of them.
    pub count: u32,
    /// A bit-field's width, else `NONE`.
    pub bits: u32,
    /// The field's own `_Alignas`, else 0. A record aligned as a whole is another type to `aarch64` with the same
    /// layout, so an alignment past the fields' types belongs to the field or to the record as declared.
    pub align_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CSignature {
    pub result: u32,
    /// Its rows of `CSignatures::parameters`.
    pub parameters_start: u32,
    pub parameters_count: u32,
    /// Of a call of a variadic function, how many of the parameters are the function's own, the rest of the types the
    /// arguments have once promoted, else `NONE`.
    pub fixed_count: u32,
}

/// C signatures over types by row.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct CSignatures {
    pub types: Vec<CType>,
    pub fields: Vec<CField>,
    pub parameters: Vec<u32>,
    pub signatures: Vec<CSignature>,
}

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PassingKind {
    /// Nothing crosses: `void`, or a record without bytes to pass.
    Ignore,
    /// One LLVM argument per part; a result of several parts is one LLVM struct of them.
    Direct,
    /// The address of the caller's copy, for a result the address the callee writes it to, `sret`.
    Indirect,
}

/// How a parameter or a result crosses.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Passing {
    pub kind: PassingKind,
    /// The alignment of an `Indirect` address; for a `Direct` one that of its stack slot, 0 the parts' own.
    pub align_bytes: u32,
    /// Whether an `Indirect` parameter's bytes lie among the stack arguments themselves, LLVM's `byval`.
    pub is_by_value: bool,
    pub parts_start: u32,
    pub parts_count: u32,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartKind {
    Integer,
    Float,
    Pointer,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartExtension {
    None,
    Zero,
    Sign,
}

/// One LLVM value and the bytes of the C value it carries. It may be wider than what is left of the value there.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Part {
    pub offset_bytes: u64,
    /// The scalar's width.
    pub bits: u32,
    /// 0 for a scalar, else a vector of that many.
    pub lanes: u32,
    /// 0 for one value, else one LLVM array of that many, which only a parameter has.
    pub count: u32,
    pub kind: PartKind,
    pub extension: PartExtension,
    padding: u16,
}

const _: () = assert!(size_of::<CType>() == 24);
const _: () = assert!(size_of::<CField>() == 24);
const _: () = assert!(size_of::<CSignature>() == 16);
const _: () = assert!(size_of::<Passing>() == 20);
const _: () = assert!(size_of::<Part>() == 24);

/// Every signature's passings, a signature's its result's and then its parameters', and their parts.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct CCalls {
    starts: Vec<u32>,
    passings: Vec<Passing>,
    parts: Vec<Part>,
}

impl CCalls {
    pub fn result(&self, signature: usize) -> Passing {
        self.passings[self.starts[signature] as usize]
    }

    pub fn parameters(&self, signature: usize) -> &[Passing] {
        &self.passings[self.starts[signature] as usize + 1..self.starts[signature + 1] as usize]
    }

    pub fn parts(&self, passing: Passing) -> &[Part] {
        &self.parts[passing.parts_start as usize..][..passing.parts_count as usize]
    }
}

/// What the shim reads. `abi` is null where the triple's own is meant, and the features stand each after a comma.
#[repr(C)]
struct Request {
    triple: *const c_char,
    abi: *const c_char,
    features: *const c_char,
    types: *const CType,
    types_count: usize,
    fields: *const CField,
    parameters: *const u32,
    signatures: *const CSignature,
    signatures_count: usize,
}

#[repr(C)]
#[derive(Default)]
struct Slices {
    passings: Slice,
    parts: Slice,
    error: Slice,
}

/// The shim's own, never read here.
#[repr(C)]
struct Answer {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn nya_c_abi_classify(request: *const Request, slices: *mut Slices) -> *mut Answer;
    fn nya_c_abi_free(answer: *mut Answer);
}

/// A name of the target table as C reads it.
fn c_text(name: &str) -> CString {
    CString::new(name).expect("no name of the target table has a zero byte")
}

impl CSignatures {
    /// Whether every id and range names rows, a type's own rows earlier ones, and every type is one C can declare: the
    /// shim builds clang's declarations without its semantic analysis, which would refuse the others.
    fn check(&self) -> Result<(), NativeError> {
        let in_range = |start: u32, count: u32, length: usize| {
            (start as usize).checked_add(count as usize).is_some_and(|end| end <= length)
        };
        let row = |start: u32, count: u32| -> Range<usize> { start as usize..start as usize + count as usize };
        let is_integer = |kind: CTypeKind| matches!(kind, CTypeKind::Unsigned | CTypeKind::Signed);
        // A field C can declare in a record of `size_bytes`: a value of its type that ends inside, an array of them or
        // a bit-field of an integer type no wider than it, aligned by itself only upwards.
        let is_field = |field: &CField, size_bytes: u64| {
            let Some(field_type) = self.types.get(field.type_id as usize) else { return false };
            if field.bits != NONE {
                let bits_max = if field_type.kind == CTypeKind::Bool { 1 } else { field_type.size_bytes * 8 };
                return (is_integer(field_type.kind) || field_type.kind == CTypeKind::Bool)
                    && (1..=bits_max).contains(&u64::from(field.bits))
                    && (field.count, field.align_bytes) == (0, 0);
            }
            let end = field_type
                .size_bytes
                .checked_mul(u64::from(field.count.max(1)))
                .and_then(|bytes| bytes.checked_add(field.offset_bits / 8));
            field_type.kind != CTypeKind::Void
                && end.is_some_and(|end| end <= size_bytes)
                && (field.align_bytes == 0
                    || (field.align_bytes.is_power_of_two() && field.align_bytes >= field_type.align_bytes))
        };
        for (index, row_type) in self.types.iter().enumerate() {
            if row_type.kind == CTypeKind::Undescribed {
                return Err(NativeError::new(format!("C type {index} is declared with what its rows cannot say")));
            }
            let is_aligned = row_type.kind == CTypeKind::Void || row_type.align_bytes.is_power_of_two();
            if !is_aligned || row_type.size_bytes > C_TYPE_BYTES_MAX {
                return Err(NativeError::new(format!("C type {index} has a size or an alignment no C type has")));
            }
            let holds = match row_type.kind {
                CTypeKind::Vector => {
                    let lane = self.types[..index].get(row_type.first as usize);
                    row_type.count > 0
                        && lane.is_some_and(|lane| is_integer(lane.kind) || lane.kind == CTypeKind::Float)
                }
                CTypeKind::Record | CTypeKind::Union => {
                    in_range(row_type.first, row_type.count, self.fields.len())
                        && self.fields[row(row_type.first, row_type.count)]
                            .iter()
                            .all(|field| (field.type_id as usize) < index && is_field(field, row_type.size_bytes))
                }
                _ => true,
            };
            if !holds {
                return Err(NativeError::new(format!("C type {index} is none C declares over the rows before it")));
            }
        }
        for (index, signature) in self.signatures.iter().enumerate() {
            let is_type = |type_id: u32| (type_id as usize) < self.types.len();
            let is_value = |type_id: u32| is_type(type_id) && self.types[type_id as usize].kind != CTypeKind::Void;
            let holds = is_type(signature.result)
                && in_range(signature.parameters_start, signature.parameters_count, self.parameters.len())
                && self.parameters[row(signature.parameters_start, signature.parameters_count)]
                    .iter()
                    .all(|type_id| is_value(*type_id))
                && (signature.fixed_count == NONE || signature.fixed_count <= signature.parameters_count);
            if !holds {
                return Err(NativeError::new(format!("C signature {index} names rows its tables do not hold")));
            }
        }
        Ok(())
    }

    /// How clang passes each signature for `triple`. A type clang lays out otherwise, a record aligned over 16 bytes
    /// passed by value and a decision of clang's that `Passing` does not hold are errors, never a guess.
    pub fn classify(&self, triple: &str) -> Result<CCalls, NativeError> {
        self.check()?;
        let triple = CString::new(triple).map_err(|_| NativeError::new("a triple with a zero byte"))?;
        let architecture = Architecture::of_triple(&triple.to_string_lossy());
        let abi = architecture.and_then(Architecture::abi).map(c_text);
        let features = c_text(architecture.map_or("", Architecture::features));
        let request = Request {
            triple: triple.as_ptr(),
            abi: abi.as_ref().map_or(std::ptr::null(), |abi| abi.as_ptr()),
            features: features.as_ptr(),
            types: self.types.as_ptr(),
            types_count: self.types.len(),
            fields: self.fields.as_ptr(),
            parameters: self.parameters.as_ptr(),
            signatures: self.signatures.as_ptr(),
            signatures_count: self.signatures.len(),
        };
        let mut slices = Slices::default();
        let _outlived = unanswered_take();
        // SAFETY: `check` held every id and range the shim follows, the tables outlive the call, their rows are
        // the shim's own, declared here and written into its `tables.h`, and the shim keeps no pointer to them.
        let answer = unsafe { nya_c_abi_classify(&request, &mut slices) };
        // SAFETY: the answer owns the tables its slices name until it is freed below, and wrote only values of the
        // enums above, which `tables.h` gives it, and `bool`s.
        let (passings, parts, error): (Vec<Passing>, Vec<Part>, Vec<u8>) =
            unsafe { (slices.passings.copy(), slices.parts.copy(), slices.error.copy()) };
        // SAFETY: the answer is the shim's own, freed once.
        unsafe { nya_c_abi_free(answer) };
        if !error.is_empty() {
            return Err(NativeError::new(String::from_utf8_lossy(&error)));
        }
        let mut starts = Vec::with_capacity(self.signatures.len() + 1);
        let mut end = 0;
        starts.push(end);
        for signature in &self.signatures {
            end += signature.parameters_count + 1;
            starts.push(end);
        }
        Ok(CCalls { starts, passings, parts })
    }
}
