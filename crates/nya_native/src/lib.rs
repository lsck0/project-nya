//! The one crate where `unsafe` is allowed, COMPILER_SPEC, Source layout, each part behind a feature of its own: the
//! safe LLVM facade, `llvm`, the clang facade, `clang`, the crash funnel's signal handler, `signal`, and the grammar's
//! compiled parser, `tree_sitter`, so a fuzz build that reaches no backend builds without LLVM. The compiler's memory,
//! `memory`, stands behind none.

#[cfg(feature = "clang")]
pub mod c_abi;
#[cfg(feature = "clang")]
pub mod clang;
pub mod memory;
pub mod meter;
#[cfg(test)]
#[path = "../../../tests/process.rs"]
#[allow(dead_code, reason = "these tests start their processes themselves, not through `cli::run`")]
mod process;
pub mod reserve;

#[cfg(feature = "llvm")]
mod llvm_arena;

#[cfg(feature = "llvm")]
pub use llvm::*;
#[cfg(feature = "llvm")]
pub use llvm_arena::{
    ArenaCounts, ArenaPart, ArenaSettings, SLICES_PER_THREAD, arena_counters_take, arena_enable, arena_is_refused,
    arena_prepare, arena_prepared_enable,
};
#[cfg(feature = "signal")]
pub use signal::*;

/// The tree-sitter grammar of R-007, generated and compiled by `build.rs`, as a language a `tree_sitter::Parser` takes.
#[cfg(feature = "tree_sitter")]
pub fn tree_sitter_language() -> tree_sitter::Language {
    unsafe extern "C" {
        fn tree_sitter_nya() -> *const ();
    }
    // SAFETY: `tree_sitter_nya` is the language function the tree-sitter CLI generated into the `parser.c` that
    // `build.rs` compiled into this crate, which is what `from_raw` asks for.
    let language = unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_nya) };
    tree_sitter::Language::new(language)
}

/// The signal handler of the crash funnel, COMPILER_SPEC, The crash funnel, its C half in `signal.c`.
#[cfg(feature = "signal")]
mod signal {
    use std::ffi::{CStr, c_char, c_int};
    use std::io;

    use crate::reserve::{ThreadStop, unanswered_take};

    // `signal.c`, built by `build.rs`. Every one is safe to call: none takes a pointer or asks anything of its caller.
    unsafe extern "C" {
        safe fn nya_signals_watch(refused_bytes_take: extern "C" fn() -> usize) -> c_int;
        safe fn nya_signals_release();
        safe fn nya_signal_wait(refused_bytes: &mut usize) -> c_int;
        safe fn nya_signal_name(number: c_int) -> *const c_char;
        safe fn nya_process_exit(code: c_int) -> !;
    }

    /// While it lives, a signal that would end the process, from LLVM, lld or an overflowed stack, stops its thread for
    /// good and wakes `signal_wait`, COMPILER_SPEC, The crash funnel. Dropped, it puts the handlers of before back.
    pub struct SignalWatch {
        _installed: (),
    }

    impl SignalWatch {
        pub fn install() -> io::Result<Self> {
            // The first call may look for the arena, which a handler must not.
            let _outlived = unanswered_take();
            match nya_signals_watch(unanswered_take) {
                0 => Ok(Self { _installed: () }),
                error => Err(io::Error::from_raw_os_error(error)),
            }
        }
    }

    impl Drop for SignalWatch {
        fn drop(&mut self) {
            nya_signals_release();
        }
    }

    /// Blocks the calling thread, one of its own, until a signal stops another under a `SignalWatch`; `None` when the
    /// wait itself fails.
    pub fn signal_wait() -> Option<ThreadStop> {
        let mut refused_bytes = 0;
        let name = nya_signal_name(nya_signal_wait(&mut refused_bytes));
        if name.is_null() {
            return None;
        }
        // SAFETY: `nya_signal_name` returns null or a string literal, NUL-terminated and live for the process.
        let signal = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
        Some(ThreadStop { signal, refused_bytes })
    }

    /// Ends the process with `code` and runs no exit handler, since a stopped thread may be inside what one tears down.
    pub fn process_exit(code: u8) -> ! {
        nya_process_exit(c_int::from(code))
    }
}

#[cfg(feature = "llvm")]
mod llvm {
    //! The safe LLVM facade, COMPILER_SPEC, Source layout: the only place that names an LLVM type. Callers see handles,
    //! `u32` indices into the facade's own tables, never an `inkwell` or `llvm_sys` type, so an LLVM upgrade edits this
    //! module alone. Every call goes through `inkwell`; what it lacks calls `llvm_sys` directly: the two TargetMachine
    //! switches FastISel and GlobalISel and FastISel's fallback diagnostics through the context's handler, R-294, an
    //! atomic exchange of a pointer, a compare exchange that is weak or whose failure ordering is stronger than its
    //! success's, an array type of more than 2^32 elements, and a global's metadata node of one operand. What `inkwell`
    //! copies into memory of its own at every call goes to `llvm_sys` too, from buffers a module's writer keeps: calls,
    //! addresses, the values of block arguments, function and struct types, constants of several values, assembly and
    //! names.
    //!
    //! A module is written inside `object_emit`'s closure, which owns the LLVM context for its run, so one module per
    //! job of `jobs::map` costs one context and nothing is shared between threads.

    use std::cell::Cell;
    use std::ffi::{CStr, c_char, c_void};
    use std::fmt;
    use std::mem::ManuallyDrop;
    use std::num::NonZeroU32;
    use std::sync::{LazyLock, Once};

    use crate::llvm_arena::{ArenaPart, SLICES_PER_THREAD};

    use inkwell::attributes::{Attribute, AttributeLoc};
    use inkwell::basic_block::BasicBlock;
    use inkwell::builder::Builder;
    use inkwell::context::Context;
    use inkwell::data_layout::DataLayout;
    use inkwell::intrinsics::Intrinsic;
    use inkwell::module::{FlagBehavior, Linkage, Module};
    use inkwell::passes::PassBuilderOptions;
    use inkwell::support::LLVMString;
    use inkwell::targets::{
        CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine, TargetMachineOptions, TargetTriple,
    };
    use inkwell::types::{
        ArrayType, AsTypeRef, BasicType, BasicTypeEnum, FloatType, FunctionType, IntType, StructType,
    };
    use inkwell::values::{
        AnyValue, AsValueRef, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, GlobalValue, IntValue,
        LLVMTailCallKind, PhiValue, PointerValue, StructValue, UnnamedAddress,
    };
    use inkwell::{AddressSpace, AtomicOrdering, FloatPredicate, GlobalVisibility, IntPredicate, OptimizationLevel};
    use llvm_sys::comdat::{LLVMGetOrInsertComdat, LLVMSetComdat};
    use llvm_sys::core::{
        LLVMAddFunction, LLVMAddGlobal, LLVMAddIncoming, LLVMBuildCall2, LLVMBuildGEP2, LLVMConstGEP2,
        LLVMConstStructInContext, LLVMConstVector, LLVMContextSetDiagnosticHandler, LLVMContextSetDiscardValueNames,
        LLVMDisposeMessage, LLVMFunctionType, LLVMGetDiagInfoDescription, LLVMGetDiagInfoSeverity, LLVMGetInlineAsm,
        LLVMGetNamedFunction, LLVMGetNamedGlobal, LLVMGlobalSetMetadata, LLVMMDNodeInContext2, LLVMSetSection,
        LLVMSetValueName2, LLVMStructTypeInContext, LLVMValueAsMetadata,
    };
    use llvm_sys::prelude::{LLVMDiagnosticInfoRef, LLVMTypeRef, LLVMValueRef};
    use llvm_sys::{LLVMAtomicRMWBinOp, LLVMDiagnosticSeverity, LLVMInlineAsmDialect};

    /// The widest integer a value may have, R-347's `u128` and `s128`.
    pub const INTEGER_BITS_MAX: u32 = 128;
    /// The narrowest integer `wasm64` computes on, and the narrowest its FastISel selects arithmetic of, R-294.
    const WASM_BITS_MIN: u32 = 32;
    /// Every target is 64-bit, R-012.
    pub const POINTER_BYTES: u32 = 8;

    /// What a facade failed at: an LLVM or clang error, or a handle or a row its caller had no right to give.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct NativeError {
        pub message: String,
    }

    impl NativeError {
        pub(crate) fn new(message: impl Into<String>) -> Self {
            Self { message: message.into() }
        }
    }

    impl fmt::Display for NativeError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str(&self.message)
        }
    }

    impl std::error::Error for NativeError {}

    fn builder_error(error: impl fmt::Display) -> NativeError {
        NativeError::new(format!("LLVM builder: {error}"))
    }

    /// What a scalar or a vector's lane is: an integer of 1 to 128 bits, or an IEEE 754 float of 16, 32 or 64.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum Lane {
        Integer(u32),
        Float(u32),
    }

    impl Lane {
        pub fn bits(self) -> u32 {
            match self {
                Self::Integer(bits) | Self::Float(bits) => bits,
            }
        }
    }

    /// A value LLVM holds, R-294: a scalar, a pointer or a vector of lanes.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum ValueType {
        Integer(u32),
        Float(u32),
        Pointer,
        Vector(Lane, u32),
    }
    const _: () = assert!(size_of::<ValueType>() == 12);

    impl ValueType {
        /// The lane of a vector, or the scalar as one; `None` for a pointer.
        pub fn lane(self) -> Option<Lane> {
            match self {
                Self::Integer(bits) => Some(Lane::Integer(bits)),
                Self::Float(bits) => Some(Lane::Float(bits)),
                Self::Vector(lane, _) => Some(lane),
                Self::Pointer => None,
            }
        }

        /// This type with `lane` in place of its own, as many of them.
        pub fn with_lane(self, lane: Lane) -> Self {
            match (self, lane) {
                (Self::Vector(_, lanes), _) => Self::Vector(lane, lanes),
                (_, Lane::Integer(bits)) => Self::Integer(bits),
                (_, Lane::Float(bits)) => Self::Float(bits),
            }
        }
    }

    /// How a C parameter or result narrower than its register is widened in it, as clang classifies a C scalar.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Extension {
        None,
        Zero,
        Sign,
    }

    /// What a C function's LLVM parameter says beside its type.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum CParameterRole {
        /// A value, widened in its register as the extension says.
        Value(Extension),
        /// A value that, if it goes to the stack, lies there at a multiple of these bytes: `alignstack`.
        StackAligned(u32),
        /// The address the callee writes its result of `size` bytes to: `sret`.
        ResultAddress { size: u64, align: u32 },
        /// The address of `size` bytes the call copies among its stack arguments: `byval`.
        CopiedBytes { size: u64, align: u32 },
    }

    /// One LLVM parameter of a C function.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct CParameter {
        pub value_type: ValueType,
        /// 0 for one value, else an array of that many.
        pub count: u32,
        pub role: CParameterRole,
    }
    const _: () = assert!(size_of::<CParameter>() == 32);

    /// A C function as LLVM declares it: several results are one struct of them.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct CPrototype {
        pub parameters: Vec<CParameter>,
        /// Of a variadic function's call, how many of the parameters are the function's own.
        pub fixed: Option<u32>,
        pub results: Vec<ValueType>,
        pub result_extension: Extension,
    }

    impl CPrototype {
        /// The parameters the function's type holds: a variadic one's own alone.
        pub fn declared(&self) -> &[CParameter] {
            let count = self.fixed.map_or(self.parameters.len(), |fixed| fixed as usize);
            self.parameters.get(..count).unwrap_or(&self.parameters)
        }
    }

    /// The integer operations LLVM gives without flags: no `nsw`, `nuw` or `exact`, R-348.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum IntegerOperation {
        Add,
        Subtract,
        Multiply,
        DivideUnsigned,
        DivideSigned,
        RemainderUnsigned,
        RemainderSigned,
        ShiftLeft,
        ShiftRightLogical,
        ShiftRightArithmetic,
        And,
        Or,
        Xor,
    }

    /// An enum of the facade with LLVM's own value beside each variant, which its `llvm` gives.
    macro_rules! llvm_values {
        (
            $(#[$enum_doc:meta])*
            pub enum $name:ident => $llvm_type:ty {
                $($(#[$variant_doc:meta])* $variant:ident => $llvm_value:expr,)*
            }
        ) => {
            $(#[$enum_doc])*
            #[derive(Clone, Copy, PartialEq, Eq, Debug)]
            pub enum $name {
                $($(#[$variant_doc])* $variant,)*
            }

            impl $name {
                fn llvm(self) -> $llvm_type {
                    match self {
                        $(Self::$variant => $llvm_value,)*
                    }
                }
            }
        };
    }

    llvm_values! {
        /// The arithmetic `llvm.*.with.overflow` intrinsics check, each on FastISel's list, R-294.
        pub enum OverflowOperation => &'static str {
            AddUnsigned => "llvm.uadd.with.overflow",
            AddSigned => "llvm.sadd.with.overflow",
            SubtractUnsigned => "llvm.usub.with.overflow",
            SubtractSigned => "llvm.ssub.with.overflow",
            MultiplyUnsigned => "llvm.umul.with.overflow",
            MultiplySigned => "llvm.smul.with.overflow",
        }
    }

    llvm_values! {
        pub enum Predicate => IntPredicate {
            Equal => IntPredicate::EQ,
            NotEqual => IntPredicate::NE,
            LessUnsigned => IntPredicate::ULT,
            LessOrEqualUnsigned => IntPredicate::ULE,
            GreaterUnsigned => IntPredicate::UGT,
            GreaterOrEqualUnsigned => IntPredicate::UGE,
            LessSigned => IntPredicate::SLT,
            LessOrEqualSigned => IntPredicate::SLE,
            GreaterSigned => IntPredicate::SGT,
            GreaterOrEqualSigned => IntPredicate::SGE,
        }
    }

    /// The float operations LLVM gives, without fast-math flags, so nothing is contracted or reordered, R-042.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum FloatOperation {
        Add,
        Subtract,
        Multiply,
        Divide,
    }

    llvm_values! {
        /// A float compare, false when either side is NaN but for `NotEqual`, which is then true.
        pub enum FloatCompare => FloatPredicate {
            Equal => FloatPredicate::OEQ,
            NotEqual => FloatPredicate::UNE,
            /// Different and neither NaN.
            OrderedNotEqual => FloatPredicate::ONE,
            Less => FloatPredicate::OLT,
            LessOrEqual => FloatPredicate::OLE,
            Greater => FloatPredicate::OGT,
            GreaterOrEqual => FloatPredicate::OGE,
        }
    }

    llvm_values! {
        /// C++20's orderings without consume, R-333.
        pub enum Ordering => AtomicOrdering {
            Relaxed => AtomicOrdering::Monotonic,
            Acquire => AtomicOrdering::Acquire,
            Release => AtomicOrdering::Release,
            AcquireRelease => AtomicOrdering::AcquireRelease,
            Sequential => AtomicOrdering::SequentiallyConsistent,
        }
    }

    llvm_values! {
        /// What an atomic read-modify-write stores.
        pub enum AtomicUpdate => LLVMAtomicRMWBinOp {
            Exchange => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpXchg,
            Add => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpAdd,
            Subtract => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpSub,
            And => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpAnd,
            Or => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpOr,
            Xor => LLVMAtomicRMWBinOp::LLVMAtomicRMWBinOpXor,
        }
    }

    /// How LLVM optimizes a module, R-069: `-O0` as it was written, or its `-O1` or `-O2` pipeline.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub enum Optimization {
        #[default]
        None,
        Less,
        Default,
    }

    impl Optimization {
        /// The level's number, as `-O2` writes it.
        pub fn number(self) -> u8 {
            match self {
                Self::None => 0,
                Self::Less => 1,
                Self::Default => 2,
            }
        }

        /// The passes LLVM runs over a module before code generation, by their name; `None` where it runs none.
        fn passes(self) -> Option<&'static str> {
            match self {
                Self::None => None,
                Self::Less => Some("default<O1>"),
                Self::Default => Some("default<O2>"),
            }
        }
    }

    /// A function the module declares or defines.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct FunctionId(pub u32);

    /// A global of the module: read-only data.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct GlobalId(pub u32);

    /// A value of the function being written; the table restarts at each `function_body_begin`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct ValueId(pub u32);
    const _: () = assert!(size_of::<ValueId>() == 4);

    /// The C function a call goes to: its address and how LLVM declares it.
    #[derive(Clone, Copy)]
    pub struct CCallee<'prototype> {
        pub address: ValueId,
        pub prototype: &'prototype CPrototype,
    }

    /// A block of the function being written; the table restarts at each `function_body_begin`, the entry block first.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct BlockId(pub u32);

    /// An argument of a block, `BlockId`'s, whose value each edge into it gives; the table restarts at each
    /// `function_body_begin`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct ArgumentId(pub u32);

    /// A block whose address `block_address` took, of any body of the module.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct BlockAddressId(pub u32);

    /// Something with an address: a function, a global or a block `block_address` named.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Address {
        Function(FunctionId),
        Global(GlobalId),
        Block(BlockAddressId),
        /// So many bytes from the start of a global, or of the one being made where it names none; it may lie outside.
        Within(Option<GlobalId>, i64),
    }

    /// The machine an object is generated for: an LLVM target triple, `x86_64-pc-linux-gnu`, its CPU, features and ABI
    /// following from its architecture, so an object is the same on every machine of the triple.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct TargetOptions {
        pub triple: String,
    }

    impl TargetOptions {
        pub fn host() -> Self {
            let triple = TargetMachine::get_default_triple();
            Self { triple: triple.as_str().to_string_lossy().into_owned() }
        }

        /// The architecture the triple's first component names, refused when R-012 has no such target.
        pub fn architecture(&self) -> Result<Architecture, NativeError> {
            Architecture::of_triple(&self.triple)
        }

        /// Whether C calls follow Windows' ABI, which the triple's operating system decides.
        pub fn is_windows(&self) -> bool {
            self.triple.split('-').any(|component| component.starts_with("windows"))
        }

        /// The instruction selection set on the target's TargetMachine at `optimization`: FastISel at `-O0` alone.
        pub fn instruction_selection(&self, optimization: Optimization) -> Result<InstructionSelection, NativeError> {
            let fast_isel = self.architecture()?.fast_isel() && optimization == Optimization::None;
            Ok(InstructionSelection { fast_isel, global_isel: false })
        }

        /// Whether every function's argument lowering falls back by design: `x86_64`'s FastISel lowers only SysV's,
        /// R-294.
        fn arguments_fall_back(&self) -> Result<bool, NativeError> {
            Ok(self.is_windows() && self.architecture()? == Architecture::X86_64)
        }
    }

    /// The instruction selection set on a TargetMachine, R-294: SelectionDAG when neither is on.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct InstructionSelection {
        pub fast_isel: bool,
        pub global_isel: bool,
    }

    /// The architectures of R-012's targets, each with what its TargetMachine needs, COMPILER_SPEC, Backends.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Architecture {
        X86_64,
        Aarch64,
        Riscv64,
        Wasm64,
    }

    impl Architecture {
        /// The architecture a triple's first component names; any other is refused.
        fn of_triple(triple: &str) -> Result<Self, NativeError> {
            match triple.split('-').next().unwrap_or_default() {
                "x86_64" => Ok(Self::X86_64),
                "aarch64" | "arm64" => Ok(Self::Aarch64),
                "riscv64" => Ok(Self::Riscv64),
                "wasm64" => Ok(Self::Wasm64),
                _ => Err(NativeError::new(format!(
                    "target {triple}: an architecture outside x86_64, aarch64, riscv64 and wasm64"
                ))),
            }
        }

        /// The `generic` CPU's features: riscv64 is RV64GC, since its `generic` CPU alone is soft-float RV64I, and
        /// wasm64 has the tail calls `musttail` needs, R-390.
        fn features(self) -> &'static str {
            match self {
                Self::Riscv64 => "+m,+a,+f,+d,+c",
                Self::Wasm64 => "+tail-call",
                Self::X86_64 | Self::Aarch64 => "",
            }
        }

        /// The ABI set on the TargetMachine and as the module flag `target-abi`, where the triple's default is not it.
        fn abi(self) -> Option<&'static str> {
            match self {
                Self::Riscv64 => Some("lp64d"),
                Self::X86_64 | Self::Aarch64 | Self::Wasm64 => None,
            }
        }

        /// The bits of the widest atomic the CPU above does without a lock, past which LLVM calls a library's.
        fn atomic_bits_max(self) -> u32 {
            match self {
                Self::Aarch64 => 128,
                Self::X86_64 | Self::Riscv64 | Self::Wasm64 => 64,
            }
        }

        /// Whether the features above hold a fused multiply-add of `f32` and `f64`; LLVM calls libm's `fma` elsewhere,
        /// which R-042 keeps out.
        fn fused_multiply_add(self) -> bool {
            matches!(self, Self::Aarch64 | Self::Riscv64)
        }

        /// Position-independent code, but on `wasm64`, where the mode is dynamic linking's: it reaches each address
        /// through a table of imported globals, which FastISel hands on, R-294.
        fn relocation_mode(self) -> RelocMode {
            match self {
                Self::Wasm64 => RelocMode::Static,
                Self::X86_64 | Self::Aarch64 | Self::Riscv64 => RelocMode::PIC,
            }
        }

        /// FastISel where LLVM has it; riscv64 has none and takes SelectionDAG, R-294.
        fn fast_isel(self) -> bool {
            !matches!(self, Self::Riscv64)
        }
    }

    /// What one `object_emit` writes beside the object.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct EmitOptions {
        /// Runs LLVM's module verifier before code generation, R-347's debug and fuzz builds.
        pub verify: bool,
        /// Returns the module's LLVM IR text after the passes, for the backend's tests. R-348's scan reads the text
        /// before them, `passes`.
        pub text: bool,
        /// Returns the module's LLVM IR on both sides of the passes.
        pub passes: bool,
        pub optimization: Optimization,
    }

    /// An object file's bytes, its FastISel fallbacks and, when asked, its module's LLVM IR as text.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct Emitted {
        pub object: Vec<u8>,
        pub text: Option<String>,
        pub fallbacks: Fallbacks,
        pub passes: Option<PassedModule>,
        /// Whether the module was generated with the TargetMachine its thread kept from an earlier one.
        pub machine_reused: bool,
    }

    /// A module on both sides of the passes of its level, `-O0` running none; the code generator follows them.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct PassedModule {
        /// The module's LLVM IR as it is handed to LLVM.
        pub text_before: String,
        /// The functions the module defines on each side, in its order.
        pub before: Vec<Definition>,
        pub after: Vec<Definition>,
    }

    /// The LLVM IR of one function a module defines.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct Definition {
        pub symbol: String,
        pub text: String,
    }
    const _: () = assert!(size_of::<Definition>() == 48);

    /// How often FastISel handed a module's code to SelectionDAG, R-294.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct Fallbacks {
        /// The fallbacks that are performance bugs.
        pub counted: u32,
        /// The argument lowerings of `x86_64` Windows and the blocks of a tail call, R-390, which fall back by design
        /// and are reported apart.
        pub apart: u32,
    }

    /// The option under which LLVM reports each fallback, off by default; release LLVM keeps no statistics to read
    /// instead. `-pass-remarks-missed` would have it quote the instruction, for 3% more instructions of every code
    /// generation.
    const FALLBACK_OPTIONS: [&CStr; 2] = [c"nya", c"-fast-isel-report-on-fallback"];
    /// What every fallback diagnostic of LLVM 23.1.7 holds, and what the ones of an argument lowering and a call go on
    /// with from there.
    const FALLBACK_TEXT: &[u8] = b"FastISel ";
    const FALLBACK_ARGUMENTS_TEXT: &[u8] = b"FastISel didn't lower all arguments";
    const FALLBACK_CALL_TEXT: &[u8] = b"FastISel missed call";

    /// What the context's handler gathers from LLVM's diagnostics while one module generates.
    #[derive(Default)]
    struct Diagnostics {
        arguments_fall_back: bool,
        /// The fallbacks but a call's.
        fallbacks: Fallbacks,
        /// The fallbacks of calls, a tail call's among them, whose remark names no instruction.
        calls: u32,
        /// The first error: a handler replaces LLVM's own, which would print it and exit the process.
        error: Option<String>,
    }

    impl Diagnostics {
        fn record(&mut self, severity: LLVMDiagnosticSeverity, description: &CStr) {
            match severity {
                LLVMDiagnosticSeverity::LLVMDSError if self.error.is_none() => {
                    self.error = Some(description.to_string_lossy().into_owned());
                }
                LLVMDiagnosticSeverity::LLVMDSRemark => self.remark_record(description.to_bytes()),
                _ => {}
            }
        }

        fn remark_record(&mut self, description: &[u8]) {
            let start = description.windows(FALLBACK_TEXT.len()).position(|window| window == FALLBACK_TEXT);
            let Some(start) = start else { return };
            let fallback = &description[start..];
            if self.arguments_fall_back && fallback.starts_with(FALLBACK_ARGUMENTS_TEXT) {
                self.fallbacks.apart += 1;
            } else if fallback.starts_with(FALLBACK_CALL_TEXT) {
                self.calls += 1;
            } else {
                self.fallbacks.counted += 1;
            }
        }

        /// Every fallback of a module holding `tail_calls` tail calls, each of which falls back at most once, by
        /// design. One LLVM never selects, in a block no edge reaches, or whose return falls back first, leaves no
        /// remark of its own, so another call's fallback in its module counts apart in its place.
        fn fallbacks_with(&self, tail_calls: u32) -> Fallbacks {
            let by_design = self.calls.min(tail_calls);
            Fallbacks {
                counted: self.fallbacks.counted + self.calls - by_design,
                apart: self.fallbacks.apart + by_design,
            }
        }
    }

    /// The handler `object_emit` sets on its context; `diagnostics` is that call's `Diagnostics`.
    extern "C" fn diagnostic_record(information: LLVMDiagnosticInfoRef, diagnostics: *mut c_void) {
        // SAFETY: LLVM calls the handler during code generation alone, on `object_emit`'s thread, with a live
        // diagnostic and the pointer `object_emit` set, to a `Diagnostics` that outlives the context and nothing else
        // borrows meanwhile; the description is a string of its own, freed here once.
        unsafe {
            let severity = LLVMGetDiagInfoSeverity(information);
            let description = LLVMGetDiagInfoDescription(information);
            (*diagnostics.cast::<Diagnostics>()).record(severity, CStr::from_ptr(description));
            LLVMDisposeMessage(description);
        }
    }

    static TARGETS_INITIALIZE: Once = Once::new();

    /// The LLVM targets R-012 needs and FastISel's fallback report, set once per process on the first code generation
    /// request.
    fn targets_initialize() {
        TARGETS_INITIALIZE.call_once(|| {
            let config = InitializationConfig::default();
            Target::initialize_x86(&config);
            Target::initialize_aarch64(&config);
            Target::initialize_riscv(&config);
            Target::initialize_webassembly(&config);
            let options: [*const c_char; FALLBACK_OPTIONS.len()] = FALLBACK_OPTIONS.map(CStr::as_ptr);
            // SAFETY: the options are NUL-terminated and `'static`, the count is theirs, and LLVM takes a null
            // overview; the `Once` has every code generation of the process wait for this call, so no thread reads the
            // options it writes.
            unsafe {
                llvm_sys::support::LLVMParseCommandLineOptions(
                    options.len() as i32,
                    options.as_ptr(),
                    std::ptr::null(),
                );
            }
            timer_groups_make();
        });
    }

    /// Has LLVM make the timer groups of its pass manager, two entries of a process-wide table that the first pass run
    /// fills and every later one reads, behind no door `llvm_arena.cpp` holds: so before any arena opens.
    fn timer_groups_make() {
        let context = Context::create();
        let module = context.create_module("timers");
        // SAFETY: the module lives, the passes are named by a C string, LLVM takes a null machine, and the options and
        // an error are each disposed once.
        unsafe {
            let options = llvm_sys::transforms::pass_builder::LLVMCreatePassBuilderOptions();
            let error = llvm_sys::transforms::pass_builder::LLVMRunPasses(
                module.as_mut_ptr(),
                c"verify".as_ptr(),
                std::ptr::null_mut(),
                options,
            );
            if !error.is_null() {
                llvm_sys::error::LLVMConsumeError(error);
            }
            llvm_sys::transforms::pass_builder::LLVMDisposePassBuilderOptions(options);
        }
    }

    fn llvm_error(step: &str, error: &LLVMString) -> NativeError {
        NativeError::new(format!("{step}: {}", error.to_string_lossy()))
    }

    /// A TargetMachine for the `generic` CPU of the triple's architecture, R-069 and R-294: at `-O0` with FastISel
    /// where the architecture has it, GlobalISel off everywhere, since AArch64 defaults to GlobalISel at `-O0`;
    /// the architecture's relocation mode in the small code model.
    fn target_machine_create(target: &TargetOptions, optimization: Optimization) -> Result<KeptMachine, NativeError> {
        let architecture = target.architecture()?;
        targets_initialize();
        let triple = TargetTriple::create(&target.triple);
        let llvm_target =
            Target::from_triple(&triple).map_err(|error| llvm_error(&format!("target {}", target.triple), &error))?;
        let mut options = TargetMachineOptions::new()
            .set_cpu("generic")
            .set_features(architecture.features())
            .set_level(match optimization {
                Optimization::None => OptimizationLevel::None,
                Optimization::Less => OptimizationLevel::Less,
                Optimization::Default => OptimizationLevel::Default,
            })
            .set_reloc_mode(architecture.relocation_mode())
            .set_code_model(CodeModel::Small);
        if let Some(abi) = architecture.abi() {
            options = options.set_abi(abi);
        }
        let machine = llvm_target
            .create_target_machine_from_options(&triple, options)
            .ok_or_else(|| NativeError::new(format!("target {}: LLVM made no TargetMachine", target.triple)))?;
        let selection = target.instruction_selection(optimization)?;
        // SAFETY: the pointer is the live TargetMachine `machine` owns, and both calls only set a flag on it.
        unsafe {
            llvm_sys::target_machine::LLVMSetTargetMachineFastISel(
                machine.as_mut_ptr(),
                i32::from(selection.fast_isel),
            );
            llvm_sys::target_machine::LLVMSetTargetMachineGlobalISel(
                machine.as_mut_ptr(),
                i32::from(selection.global_isel),
            );
        }
        let (module_triple, data_layout) = (machine.get_triple(), machine.get_target_data().get_data_layout());
        Ok(KeptMachine {
            triple: target.triple.clone(),
            optimization,
            machine,
            architecture,
            module_triple,
            data_layout,
        })
    }

    /// A TargetMachine with what it was made for, and the triple and data layout every module of it has.
    struct KeptMachine {
        triple: String,
        optimization: Optimization,
        machine: TargetMachine,
        architecture: Architecture,
        module_triple: TargetTriple,
        data_layout: DataLayout,
    }

    thread_local! {
        /// The thread's last TargetMachine: a module for the same target and optimization reuses it, and the subtarget
        /// it built, R-069. It is out of the slot while a module uses it, so one that fails leaves none behind.
        static MACHINE: Cell<Option<KeptMachine>> = const { Cell::new(None) };
        /// The same of each of the thread's slices, whose image holds the machine: it is forgotten, never dropped.
        static SLICE_MACHINES: Cell<[Option<ManuallyDrop<KeptMachine>>; SLICES_PER_THREAD]> =
            const { Cell::new([None, None]) };
    }

    impl KeptMachine {
        fn serves(&self, target: &TargetOptions, optimization: Optimization) -> bool {
            self.triple == target.triple && self.optimization == optimization
        }
    }

    /// Writes one module through `write` and generates its object for `target`; the module's identifier and source file
    /// name are `name`, so an object names nothing of the machine that built it.
    pub fn object_emit<Write>(
        name: &str,
        target: &TargetOptions,
        options: EmitOptions,
        write: Write,
    ) -> Result<Emitted, NativeError>
    where
        Write: FnOnce(&mut ModuleWriter<'_>) -> Result<(), NativeError>,
    {
        targets_initialize();
        // The first local, so the last dropped: everything of the part is gone or forgotten when its slice is reset.
        let mut arena = ArenaPart::open();
        let mut machine_reused = false;
        let kept = match arena.as_ref() {
            Some(part) => {
                let mut machines = SLICE_MACHINES.take();
                let machine = machines[part.turn].take();
                SLICE_MACHINES.set(machines);
                match machine.filter(|kept| part.image_stands && kept.serves(target, options.optimization)) {
                    Some(kept) => {
                        machine_reused = true;
                        ManuallyDrop::into_inner(kept)
                    }
                    None => {
                        part.empty();
                        let kept = target_machine_create(target, options.optimization)?;
                        part.image_save();
                        kept
                    }
                }
            }
            None => {
                let kept = MACHINE.take().filter(|kept| kept.serves(target, options.optimization));
                machine_reused = kept.is_some();
                kept.map_or_else(|| target_machine_create(target, options.optimization), Ok)?
            }
        };
        // Declared before the context, whose handler points at it, so it outlives it.
        let mut diagnostics =
            Diagnostics { arguments_fall_back: target.arguments_fall_back()?, ..Diagnostics::default() };
        let diagnostics_pointer = &raw mut diagnostics;
        let context = Context::create();
        // The names of blocks and instructions, which no object holds, are kept for a reader of the text alone.
        let names_discard = !options.text && !options.passes;
        // SAFETY: the context is live, and `diagnostics_pointer` points at a local that outlives it.
        unsafe {
            LLVMContextSetDiscardValueNames(context.raw(), names_discard.into());
            LLVMContextSetDiagnosticHandler(
                context.raw(),
                Some(diagnostic_record),
                diagnostics_pointer.cast::<c_void>(),
            );
        }
        let module = context.create_module(name);
        module.set_source_file_name(name);
        module.set_triple(&kept.module_triple);
        module.set_data_layout(&kept.data_layout);
        if let Some(abi) = kept.architecture.abi() {
            module.add_metadata_flag("target-abi", FlagBehavior::Error, context.metadata_string(abi));
        }
        let mut writer = ModuleWriter {
            context: &context,
            builder: context.create_builder(),
            slot_builder: context.create_builder(),
            module,
            architecture: kept.architecture,
            constant_linkage: if target.is_windows() && kept.architecture == Architecture::Aarch64 {
                Linkage::Internal
            } else {
                Linkage::Private
            },
            tail_calls: 0,
            function_attributes: FunctionAttributes::new(&context),
            intrinsics: Vec::new(),
            memory_copy_function: None,
            functions: Vec::new(),
            globals: Vec::new(),
            values: Vec::new(),
            blocks: Vec::new(),
            arguments: Vec::new(),
            block_addresses: Vec::new(),
            operands: Vec::new(),
            member_types: Vec::new(),
            name: Vec::new(),
            current: None,
        };
        write(&mut writer)?;
        if options.verify {
            writer.module.verify().map_err(|error| llvm_error("LLVM verifier", &error))?;
        }
        let before = options.passes.then(|| (writer.module.print_to_string().to_string(), definitions(&writer.module)));
        if let Some(passes) = options.optimization.passes() {
            let ran = writer.module.run_passes(passes, &kept.machine, PassBuilderOptions::create());
            ran.map_err(|error| llvm_error("LLVM passes", &error))?;
        }
        let passes = before.map(|(text_before, before)| PassedModule {
            text_before,
            before,
            after: definitions(&writer.module),
        });
        let text = options.text.then(|| writer.module.print_to_string().to_string());
        let buffer = kept.machine.write_to_memory_buffer(&writer.module, FileType::Object);
        let buffer = buffer.map_err(|error| llvm_error("LLVM code generation", &error))?;
        let object = buffer.as_slice().to_vec();
        // SAFETY: the pointer is `diagnostics`'s, and LLVM writes through it only inside the calls above.
        let gathered = unsafe { &*diagnostics_pointer };
        if let Some(error) = &gathered.error {
            return Err(NativeError::new(format!("LLVM code generation: {error}")));
        }
        let fallbacks = gathered.fallbacks_with(writer.tail_calls);
        if arena.as_ref().is_some_and(|part| part.forgets) {
            writer.llvm_forget();
            std::mem::forget(context);
        } else {
            drop(writer);
            drop(context);
        }
        match &mut arena {
            Some(part) => {
                part.image_keep();
                let mut machines = SLICE_MACHINES.take();
                machines[part.turn] = Some(ManuallyDrop::new(kept));
                SLICE_MACHINES.set(machines);
            }
            None => MACHINE.set(Some(kept)),
        }
        Ok(Emitted { object, text, fallbacks, passes, machine_reused })
    }

    /// Each function the module defines, in its order.
    fn definitions(module: &Module<'_>) -> Vec<Definition> {
        module
            .get_functions()
            .filter(|function| function.count_basic_blocks() > 0)
            .map(|function| Definition {
                symbol: function.get_name().to_string_lossy().into_owned(),
                text: function.print_to_string().to_string(),
            })
            .collect()
    }

    /// `$body` over two operands, both scalars, `IntValue` or `FloatValue`, or both vectors, which `inkwell` builds
    /// alike but types apart.
    macro_rules! operand_values {
        ($scalar:ident, $left:expr, $right:expr, |$l:ident, $r:ident| $body:expr) => {
            match ($left, $right) {
                (BasicValueEnum::$scalar($l), BasicValueEnum::$scalar($r)) => $body.map(BasicValueEnum::from),
                (BasicValueEnum::VectorValue($l), BasicValueEnum::VectorValue($r)) => $body.map(BasicValueEnum::from),
                _ => return Err(NativeError::new("number operands of two kinds")),
            }
            .map_err(builder_error)
        };
    }

    /// `$body` over a value and the type it is cast to, both scalars or both vectors.
    macro_rules! cast_value {
        ($value:expr, $from:ident, $to:expr, $into:ident, |$v:ident, $t:ident| $body:expr) => {
            match ($value, $to) {
                (BasicValueEnum::$from($v), BasicTypeEnum::$into($t)) => $body.map(BasicValueEnum::from),
                (BasicValueEnum::VectorValue($v), BasicTypeEnum::VectorType($t)) => $body.map(BasicValueEnum::from),
                _ => return Err(NativeError::new("a cast between two kinds of value")),
            }
            .map_err(builder_error)
        };
    }

    /// The entry of a writer's table that a handle's `index` names, or the error `unknown` of a handle it never gave.
    fn entry_find<Entry: Copy>(table: &[Entry], index: u32, unknown: &str) -> Result<Entry, NativeError> {
        table.get(index as usize).copied().ok_or_else(|| NativeError::new(unknown))
    }

    /// A list's length as LLVM's C interface takes it.
    fn length_for_c(length: usize) -> u32 {
        u32::try_from(length).expect("a list LLVM takes has fewer than 2^32 entries")
    }

    /// Adds `entry` to a writer's table and gives the index its handle holds.
    fn entry_push<Entry>(table: &mut Vec<Entry>, entry: Entry) -> u32 {
        table.push(entry);
        (table.len() - 1) as u32
    }

    /// The integer constant of `integer_type` whose bits are the low ones of `value`.
    fn integer_of_bits(integer_type: IntType<'_>, value: u128) -> IntValue<'_> {
        integer_type.const_int_arbitrary_precision(&[value as u64, (value >> 64) as u64])
    }

    /// The kinds of the attributes the facade writes: LLVM finds one by its name's text and never changes it.
    struct AttributeKinds {
        align: u32,
        alignstack: u32,
        byval: u32,
        nest: u32,
        nomerge: u32,
        signext: u32,
        sret: u32,
        zeroext: u32,
    }

    static ATTRIBUTE_KINDS: LazyLock<AttributeKinds> = LazyLock::new(|| AttributeKinds {
        align: Attribute::get_named_enum_kind_id("align"),
        alignstack: Attribute::get_named_enum_kind_id("alignstack"),
        byval: Attribute::get_named_enum_kind_id("byval"),
        nest: Attribute::get_named_enum_kind_id("nest"),
        nomerge: Attribute::get_named_enum_kind_id("nomerge"),
        signext: Attribute::get_named_enum_kind_id("signext"),
        sret: Attribute::get_named_enum_kind_id("sret"),
        zeroext: Attribute::get_named_enum_kind_id("zeroext"),
    });

    /// The attributes of every function, made once for a module.
    struct FunctionAttributes {
        no_builtins: Attribute,
        disable_tail_calls: Attribute,
        frame_pointer: Attribute,
    }

    impl FunctionAttributes {
        fn new(context: &Context) -> Self {
            Self {
                no_builtins: context.create_string_attribute("no-builtins", ""),
                disable_tail_calls: context.create_string_attribute("disable-tail-calls", "true"),
                frame_pointer: context.create_string_attribute("frame-pointer", "all"),
            }
        }
    }

    /// The function a body is being written into.
    struct Current<'context> {
        function: FunctionValue<'context>,
        entry: BasicBlock<'context>,
    }

    /// One LLVM module being written; every LLVM value it makes stays in its tables, named by handles. Three lists hold
    /// what is being made, so that nothing makes a list of its own: `operands` the arguments of a call or the members of
    /// a constant, `member_types` the parameters of a function type or the members of a struct type, and `name` the last
    /// name `name_for_c` gave.
    pub struct ModuleWriter<'context> {
        context: &'context Context,
        builder: Builder<'context>,
        /// Places stack slots at the top of the entry block, ahead of the body's instructions.
        slot_builder: Builder<'context>,
        module: Module<'context>,
        architecture: Architecture,
        /// Of every constant: private, but internal on AArch64 Windows. COFF reaches a private symbol as an offset into
        /// its section, and AArch64's call has no place for one, so a call through a constant's address would have no
        /// object there.
        constant_linkage: Linkage,
        /// The tail calls written so far.
        tail_calls: u32,
        function_attributes: FunctionAttributes,
        /// The intrinsics declared so far, each with the type it is overloaded on: LLVM finds one by its name's text and
        /// again by its mangled name.
        intrinsics: Vec<(&'static str, Option<BasicTypeEnum<'context>>, FunctionValue<'context>)>,
        memory_copy_function: Option<FunctionValue<'context>>,
        functions: Vec<FunctionValue<'context>>,
        globals: Vec<GlobalValue<'context>>,
        values: Vec<BasicValueEnum<'context>>,
        blocks: Vec<BasicBlock<'context>>,
        arguments: Vec<PhiValue<'context>>,
        block_addresses: Vec<PointerValue<'context>>,
        operands: Vec<LLVMValueRef>,
        member_types: Vec<LLVMTypeRef>,
        name: Vec<u8>,
        current: Option<Current<'context>>,
    }

    impl<'context> ModuleWriter<'context> {
        /// Leaves LLVM's part of the writer to the reset of its slice. Its tables are Rust's memory, and go.
        fn llvm_forget(self) {
            std::mem::forget((self.builder, self.slot_builder, self.module));
        }

        fn integer_type(&self, bits: u32) -> Result<IntType<'context>, NativeError> {
            match NonZeroU32::new(bits) {
                Some(width) if bits <= INTEGER_BITS_MAX => {
                    self.context.custom_width_int_type(width).map_err(|error| NativeError::new(error.to_owned()))
                }
                _ => Err(NativeError::new(format!("an integer of {bits} bits"))),
            }
        }

        fn float_type(&self, bits: u32) -> Result<FloatType<'context>, NativeError> {
            match bits {
                16 => Ok(self.context.f16_type()),
                32 => Ok(self.context.f32_type()),
                64 => Ok(self.context.f64_type()),
                // A `long double` on its way to C and back, R-304.
                80 => Ok(self.context.x86_f80_type()),
                128 => Ok(self.context.f128_type()),
                _ => Err(NativeError::new(format!("a float of {bits} bits"))),
            }
        }

        /// `size` bytes as a type, `[size x i8]`, whose count `inkwell` takes in 32 bits alone.
        fn bytes_type(&self, size: u64) -> ArrayType<'context> {
            // SAFETY: the element is the live context's `i8`, sized and so an array's, and what LLVM returns is an
            // array type of the same context.
            unsafe { ArrayType::new(llvm_sys::core::LLVMArrayType2(self.context.i8_type().as_type_ref(), size)) }
        }

        fn basic_type(&self, value_type: ValueType) -> Result<BasicTypeEnum<'context>, NativeError> {
            match value_type {
                ValueType::Integer(bits) => Ok(self.integer_type(bits)?.into()),
                ValueType::Float(bits) => Ok(self.float_type(bits)?.into()),
                ValueType::Pointer => Ok(self.context.ptr_type(AddressSpace::default()).into()),
                ValueType::Vector(Lane::Integer(bits), lanes) => Ok(self.integer_type(bits)?.vec_type(lanes).into()),
                ValueType::Vector(Lane::Float(bits), lanes) => Ok(self.float_type(bits)?.vec_type(lanes).into()),
            }
        }

        /// The type of `count` values as one array, 0 for the one value itself.
        fn array_or_value_type(&self, value: ValueType, count: u32) -> Result<BasicTypeEnum<'context>, NativeError> {
            let value_type = self.basic_type(value)?;
            Ok(if count == 0 { value_type } else { value_type.array_type(count).into() })
        }

        fn function_type(
            &mut self,
            parameters: &[ValueType],
            result: Option<ValueType>,
        ) -> Result<FunctionType<'context>, NativeError> {
            let result = match result {
                Some(result) => self.basic_type(result)?.as_type_ref(),
                None => self.context.void_type().as_type_ref(),
            };
            self.member_types.clear();
            for parameter in parameters {
                let parameter = self.basic_type(*parameter)?;
                self.member_types.push(parameter.as_type_ref());
            }
            let is_variadic = false;
            Ok(self.function_type_of_members(result, is_variadic))
        }

        /// The type of a function whose parameters are `member_types`.
        fn function_type_of_members(&mut self, result: LLVMTypeRef, is_variadic: bool) -> FunctionType<'context> {
            let count = length_for_c(self.member_types.len());
            // SAFETY: the result and the `count` parameters are types of the live context, the parameters first class
            // ones, and LLVM copies them before the call returns.
            unsafe {
                FunctionType::new(LLVMFunctionType(result, self.member_types.as_mut_ptr(), count, is_variadic.into()))
            }
        }

        /// The struct whose members are `member_types`.
        fn struct_type_of_members(&mut self, is_packed: bool) -> StructType<'context> {
            let count = length_for_c(self.member_types.len());
            let members = self.member_types.as_mut_ptr();
            // SAFETY: the `count` members are sized types of the live context, and LLVM copies them before the call
            // returns.
            unsafe { StructType::new(LLVMStructTypeInContext(self.context.raw(), members, count, is_packed.into())) }
        }

        fn function(&self, function: FunctionId) -> Result<FunctionValue<'context>, NativeError> {
            entry_find(&self.functions, function.0, "an unknown function")
        }

        fn global(&self, global: GlobalId) -> Result<GlobalValue<'context>, NativeError> {
            entry_find(&self.globals, global.0, "an unknown global")
        }

        fn value(&self, value: ValueId) -> Result<BasicValueEnum<'context>, NativeError> {
            entry_find(&self.values, value.0, "an unknown value")
        }

        fn integer(&self, value: ValueId) -> Result<IntValue<'context>, NativeError> {
            match self.value(value)? {
                BasicValueEnum::IntValue(integer) => Ok(integer),
                _ => Err(NativeError::new("an integer operand that is no integer")),
            }
        }

        fn pointer(&self, value: ValueId) -> Result<PointerValue<'context>, NativeError> {
            match self.value(value)? {
                BasicValueEnum::PointerValue(pointer) => Ok(pointer),
                _ => Err(NativeError::new("a pointer operand that is no pointer")),
            }
        }

        /// The type of a value of the table, read back from LLVM.
        pub fn value_type(&self, value: ValueId) -> Result<ValueType, NativeError> {
            let lane = |element: BasicTypeEnum<'context>| match element {
                BasicTypeEnum::IntType(integer) => Ok(Lane::Integer(integer.get_bit_width())),
                BasicTypeEnum::FloatType(float) => Ok(Lane::Float(float.get_bit_width())),
                _ => Err(NativeError::new("a value of no type the facade makes")),
            };
            match self.value(value)?.get_type() {
                BasicTypeEnum::PointerType(_) => Ok(ValueType::Pointer),
                BasicTypeEnum::VectorType(vector) => {
                    Ok(ValueType::Vector(lane(vector.get_element_type())?, vector.get_size()))
                }
                scalar => Ok(ValueType::Integer(1).with_lane(lane(scalar)?)),
            }
        }

        fn current(&self) -> Result<&Current<'context>, NativeError> {
            self.current.as_ref().ok_or_else(|| NativeError::new("an instruction outside a function body"))
        }

        fn value_push(&mut self, value: BasicValueEnum<'context>) -> ValueId {
            ValueId(entry_push(&mut self.values, value))
        }

        /// Takes the member at `index` out of a struct that an instruction gave.
        fn member_push(&mut self, structure: StructValue<'context>, index: u32) -> Result<ValueId, NativeError> {
            let member = self.builder.build_extract_value(structure, index, "").map_err(builder_error)?;
            Ok(self.value_push(member))
        }

        fn address_pointer(&self, address: Address) -> Result<PointerValue<'context>, NativeError> {
            match address {
                Address::Function(function) => Ok(self.function(function)?.as_global_value().as_pointer_value()),
                Address::Global(global) => Ok(self.global(global)?.as_pointer_value()),
                Address::Block(address) => entry_find(&self.block_addresses, address.0, "an unknown block address"),
                Address::Within(global, offset) => {
                    let own = GlobalId((self.globals.len() as u32).saturating_sub(1));
                    let start = self.global(global.unwrap_or(own))?.as_pointer_value();
                    let byte = self.context.i8_type().as_type_ref();
                    let mut index = self.context.i64_type().const_int(offset as u64, true).as_value_ref();
                    // SAFETY: a constant GEP over `i8` with one index computes an address and reads nothing, and LLVM
                    // reads the index before the call returns.
                    Ok(unsafe { PointerValue::new(LLVMConstGEP2(byte, start.as_value_ref(), &raw mut index, 1)) })
                }
            }
        }

        /// Declares a function, defined later by `function_body_begin` or imported from another object; a name declared
        /// before is the same function. It carries `no-builtins`, so LLVM recognizes no library function in a
        /// definition and infers no attribute for a C declaration of `write`'s name and type, R-294. A definition
        /// carries `disable-tail-calls` too, which turns off `tailcallelim` and reaches no `musttail`, R-390, and
        /// `frame-pointer`, so one chain of frames leads through every function, a leaf too, R-208.
        pub fn function_declare(
            &mut self,
            name: &str,
            parameters: &[ValueType],
            result: Option<ValueType>,
        ) -> Result<FunctionId, NativeError> {
            let function_type = self.function_type(parameters, result)?;
            self.function_push(name, function_type)
        }

        /// Declares a C function as `function_declare` does a nya one.
        pub fn function_declare_c(&mut self, name: &str, prototype: &CPrototype) -> Result<FunctionId, NativeError> {
            let function_type = self.function_type_c(prototype)?;
            let declared = self.function_push(name, function_type)?;
            let function = self.function(declared)?;
            self.c_attributes_add(prototype, prototype.declared(), |location, attribute| {
                function.add_attribute(location, attribute);
            });
            Ok(declared)
        }

        fn function_type_c(&mut self, prototype: &CPrototype) -> Result<FunctionType<'context>, NativeError> {
            let result = match prototype.results.as_slice() {
                [] => self.context.void_type().as_type_ref(),
                [result] => self.basic_type(*result)?.as_type_ref(),
                results => {
                    self.member_types.clear();
                    for result in results {
                        let result = self.basic_type(*result)?;
                        self.member_types.push(result.as_type_ref());
                    }
                    let is_packed = false;
                    self.struct_type_of_members(is_packed).as_type_ref()
                }
            };
            self.member_types.clear();
            for parameter in prototype.declared() {
                let parameter = self.array_or_value_type(parameter.value_type, parameter.count)?;
                self.member_types.push(parameter.as_type_ref());
            }
            Ok(self.function_type_of_members(result, prototype.fixed.is_some()))
        }

        /// Calls `add` with each attribute of a C function's or call's result and `parameters`, and where it stands.
        fn c_attributes_add<Add>(&self, prototype: &CPrototype, parameters: &[CParameter], mut add: Add)
        where
            Add: FnMut(AttributeLoc, Attribute),
        {
            if let Some(extension) = self.extension_attribute(prototype.result_extension) {
                add(AttributeLoc::Return, extension);
            }
            for (index, parameter) in (0..).zip(parameters) {
                let location = AttributeLoc::Param(index);
                match parameter.role {
                    CParameterRole::Value(extension) => {
                        if let Some(extension) = self.extension_attribute(extension) {
                            add(location, extension);
                        }
                    }
                    CParameterRole::StackAligned(align) => {
                        add(location, self.number_attribute(ATTRIBUTE_KINDS.alignstack, align));
                    }
                    CParameterRole::ResultAddress { size, align } => {
                        add(location, self.bytes_attribute(ATTRIBUTE_KINDS.sret, size));
                        add(location, self.number_attribute(ATTRIBUTE_KINDS.align, align));
                    }
                    CParameterRole::CopiedBytes { size, align } => {
                        add(location, self.bytes_attribute(ATTRIBUTE_KINDS.byval, size));
                        add(location, self.number_attribute(ATTRIBUTE_KINDS.align, align));
                    }
                }
            }
        }

        fn number_attribute(&self, kind: u32, number: u32) -> Attribute {
            self.context.create_enum_attribute(kind, number.into())
        }

        /// An attribute whose type is `size` bytes.
        fn bytes_attribute(&self, kind: u32, size: u64) -> Attribute {
            self.context.create_type_attribute(kind, self.bytes_type(size).into())
        }

        fn function_push(
            &mut self,
            name: &str,
            function_type: FunctionType<'context>,
        ) -> Result<FunctionId, NativeError> {
            let name = self.name_for_c(name);
            let module = self.module.as_mut_ptr();
            // SAFETY: the module is live and `name` stands until the next one; a function of the name is the module's.
            let declared = unsafe { FunctionValue::new(LLVMGetNamedFunction(module, name)) };
            if let Some(function) = declared {
                return Ok(FunctionId(entry_push(&mut self.functions, function)));
            }
            // SAFETY: as above, and the type is the live context's.
            let added = unsafe { FunctionValue::new(LLVMAddFunction(module, name, function_type.as_type_ref())) };
            let function = added.ok_or_else(|| NativeError::new("LLVM added no function"))?;
            function.add_attribute(AttributeLoc::Function, self.function_attributes.no_builtins);
            Ok(FunctionId(entry_push(&mut self.functions, function)))
        }

        /// `name` with the zero byte after it that LLVM's C interface reads to, in memory every name of the module
        /// shares, so it stands until the next one.
        fn name_for_c(&mut self, name: &str) -> *const c_char {
            self.name.clear();
            self.name.extend_from_slice(name.as_bytes());
            self.name.push(0);
            self.name.as_ptr().cast::<c_char>()
        }

        /// Keeps a function about to be defined to this module, so every module may hold its own copy.
        pub fn function_internal(&mut self, function: FunctionId) -> Result<(), NativeError> {
            self.function(function)?.set_linkage(Linkage::Internal);
            Ok(())
        }

        /// Lets every module that names a function about to be defined hold the same definition: LLVM drops it where
        /// the module's code no longer names it, and the linker binds the name to one. It lies in the section of the
        /// module's other functions, as the records of its traps need.
        pub fn function_copied(&mut self, function: FunctionId) -> Result<(), NativeError> {
            self.function(function)?.set_linkage(Linkage::LinkOnceODR);
            Ok(())
        }

        /// Makes the last parameter of a function about to be defined the one `call_value` passes an environment in.
        pub fn function_takes_environment(&mut self, function: FunctionId) -> Result<(), NativeError> {
            let function = self.function(function)?;
            let last = AttributeLoc::Param(function.count_params() - 1);
            function.add_attribute(last, self.flag_attribute(ATTRIBUTE_KINDS.nest));
            Ok(())
        }

        /// Keeps every call of `function`, defined here or not: none is removed, repeated, merged with another or
        /// replaced by its body, R-350. An argument a definition here never reads may still be dropped.
        pub fn function_opaque(&mut self, function: FunctionId) -> Result<(), NativeError> {
            let function = self.function(function)?;
            for name in ["noduplicate", "nomerge", "noinline", "optnone"] {
                let attribute = self.flag_attribute(Attribute::get_named_enum_kind_id(name));
                function.add_attribute(AttributeLoc::Function, attribute);
            }
            Ok(())
        }

        /// Whether the target has a fused multiply-add, which `float_multiply_add` needs.
        pub fn has_fused_multiply_add(&self) -> bool {
            self.architecture.fused_multiply_add()
        }

        /// A read-only global holding `bytes`, a pointer to `target` written over the eight bytes at each relocation's
        /// offset; seen by its module alone, its address insignificant, so equal data may share one copy.
        pub fn constant_global(
            &mut self,
            bytes: &[u8],
            relocations: &[(u32, Address)],
            align: u32,
        ) -> Result<GlobalId, NativeError> {
            let pointer = self.context.ptr_type(AddressSpace::default()).as_type_ref();
            self.member_types.clear();
            self.operands.clear();
            let mut position = 0usize;
            for &(offset, _) in relocations {
                let offset = offset as usize;
                let run = bytes.get(position..offset).ok_or_else(|| NativeError::new("a relocation out of order"))?;
                if !run.is_empty() {
                    self.byte_run_push(run);
                }
                self.member_types.push(pointer);
                self.operands.push(std::ptr::null_mut());
                position = offset + POINTER_BYTES as usize;
            }
            let tail = bytes.get(position..).ok_or_else(|| NativeError::new("a relocation past the constant's end"))?;
            if !tail.is_empty() || self.operands.is_empty() {
                self.byte_run_push(tail);
            }

            // The global stands before its addresses, one of which may be its own.
            let is_packed = true;
            let global_type = self.struct_type_of_members(is_packed);
            let global = self.module.add_global(global_type, Some(AddressSpace::default()), "");
            let made = GlobalId(entry_push(&mut self.globals, global));
            let mut targets = relocations.iter().map(|(_, target)| *target);
            for index in 0..self.operands.len() {
                if self.operands[index].is_null() {
                    let target = targets.next().ok_or_else(|| NativeError::new("an address without its target"))?;
                    self.operands[index] = self.address_pointer(target)?.as_value_ref();
                }
            }

            let count = length_for_c(self.operands.len());
            // SAFETY: the `count` members are constants of the live context, and LLVM copies the list of them before the
            // call returns.
            let value = unsafe {
                let members = self.operands.as_mut_ptr();
                StructValue::new(LLVMConstStructInContext(self.context.raw(), members, count, is_packed.into()))
            };
            global.set_initializer(&value);
            global.set_constant(true);
            global.set_linkage(self.constant_linkage);
            global.set_unnamed_address(UnnamedAddress::Global);
            global.set_alignment(align);
            Ok(made)
        }

        /// Adds a stretch of a constant's bytes to the members being gathered.
        fn byte_run_push(&mut self, run: &[u8]) {
            self.member_types.push(self.bytes_type(run.len() as u64).as_type_ref());
            let is_terminated = false;
            self.operands.push(self.context.const_string(run, is_terminated).as_value_ref());
        }

        /// Makes a constant global one the linker keeps a single copy of among the objects that hold it, `name` telling
        /// its contents; no other library sees it.
        pub fn global_share(&mut self, global: GlobalId, name: &str) -> Result<(), NativeError> {
            let global = self.global(global)?;
            // SAFETY: the global is the live module's, and LLVM copies the bytes of `name` before the call returns.
            unsafe { LLVMSetValueName2(global.as_value_ref(), name.as_ptr().cast::<c_char>(), name.len()) };
            global.set_linkage(Linkage::LinkOnceODR);
            global.set_visibility(GlobalVisibility::Hidden);
            let name = self.name_for_c(name);
            // SAFETY: the module is live, the global its own, and `name` stands until the next one.
            unsafe { LLVMSetComdat(global.as_value_ref(), LLVMGetOrInsertComdat(self.module.as_mut_ptr(), name)) };
            Ok(())
        }

        /// Puts a global into `section`, which the linker keeps only with the section of `kept_with`, where that is
        /// given and the object is an ELF one.
        pub fn global_section(
            &mut self,
            global: GlobalId,
            section: &str,
            kept_with: Option<FunctionId>,
        ) -> Result<(), NativeError> {
            let global = self.global(global)?;
            let section = self.name_for_c(section);
            // SAFETY: the global is the live module's, and LLVM copies the section's name before the call returns.
            unsafe { LLVMSetSection(global.as_value_ref(), section) };
            if let Some(function) = kept_with {
                let function = self.function(function)?.as_value_ref();
                // SAFETY: the global and the function are the live module's and the node the live context's, whose one
                // operand is read before the call returns.
                unsafe {
                    let mut kept_with = LLVMValueAsMetadata(function);
                    let node = LLVMMDNodeInContext2(self.context.raw(), &raw mut kept_with, 1);
                    LLVMGlobalSetMetadata(global.as_value_ref(), self.context.get_kind_id("associated"), node);
                }
            }
            Ok(())
        }

        /// Declares data another object or library may define, `name`; its address is null where nothing does. Where it
        /// `is_hidden`, only the output itself may, as the linker does a section's bounds.
        pub fn global_declare_weak(&mut self, name: &str, is_hidden: bool) -> GlobalId {
            let global = self.global_add(self.context.i8_type().as_type_ref(), name);
            global.set_linkage(Linkage::ExternalWeak);
            global.set_visibility(if is_hidden { GlobalVisibility::Hidden } else { GlobalVisibility::Default });
            GlobalId(entry_push(&mut self.globals, global))
        }

        fn global_add(&mut self, global_type: LLVMTypeRef, name: &str) -> GlobalValue<'context> {
            let name = self.name_for_c(name);
            // SAFETY: the module is live, the type its context's, and `name` stands until the next one.
            unsafe { GlobalValue::new(LLVMAddGlobal(self.module.as_mut_ptr(), global_type, name)) }
        }

        /// A global of `size` bytes, zero when the program starts, that the module's code alone reads and writes.
        pub fn variable_global(&mut self, size: u64, align: u32) -> GlobalId {
            let bytes = self.bytes_type(size);
            let global = self.module.add_global(bytes, None, "");
            global.set_initializer(&bytes.const_zero());
            global.set_linkage(Linkage::Private);
            global.set_alignment(align);
            GlobalId(entry_push(&mut self.globals, global))
        }

        /// The address of the pointer each thread has under `name`, null at its start, one for the whole program.
        pub fn thread_pointer(&mut self, name: &str) -> ValueId {
            let name_for_c = self.name_for_c(name);
            // SAFETY: the module is live and `name_for_c` stands until the next name; a global of the name is the
            // module's, and null is none.
            let declared = unsafe { LLVMGetNamedGlobal(self.module.as_mut_ptr(), name_for_c) };
            if !declared.is_null() {
                // SAFETY: `declared` is a global of the live module.
                let word = unsafe { PointerValue::new(declared) };
                return self.value_push(word.into());
            }
            let pointer = self.context.ptr_type(AddressSpace::default());
            let word = self.global_add(pointer.as_type_ref(), name);
            word.set_initializer(&pointer.const_null());
            word.set_linkage(Linkage::LinkOnceODR);
            word.set_thread_local(true);
            self.value_push(word.as_pointer_value().into())
        }

        /// Makes a function the module defines one that other objects of the output call and may define too, each
        /// definition the same: the linker keeps one, and nothing outside the output sees it.
        pub fn function_shared(&mut self, function: FunctionId) -> Result<(), NativeError> {
            let function = self.function(function)?;
            let global = function.as_global_value();
            global.set_linkage(Linkage::WeakODR);
            global.set_visibility(GlobalVisibility::Hidden);
            // SAFETY: the module is live, the function its own, and LLVM reads the function's name, which ends in a zero
            // byte, before the call returns.
            unsafe {
                let comdat = LLVMGetOrInsertComdat(self.module.as_mut_ptr(), function.get_name().as_ptr());
                LLVMSetComdat(global.as_value_ref(), comdat);
            }
            Ok(())
        }

        /// Starts the body of a declared function; its values restart from zero.
        pub fn function_body_begin(&mut self, function: FunctionId) -> Result<(), NativeError> {
            let function = self.function(function)?;
            function.add_attribute(AttributeLoc::Function, self.function_attributes.disable_tail_calls);
            function.add_attribute(AttributeLoc::Function, self.function_attributes.frame_pointer);
            let entry = self.context.append_basic_block(function, "entry\0");
            self.builder.position_at_end(entry);
            self.values.clear();
            self.blocks.clear();
            self.blocks.push(entry);
            self.arguments.clear();
            self.current = Some(Current { function, entry });
            Ok(())
        }

        fn block(&self, block: BlockId) -> Result<BasicBlock<'context>, NativeError> {
            entry_find(&self.blocks, block.0, "an unknown block")
        }

        /// A new block after the body's others; instructions still go where they went.
        pub fn block_create(&mut self) -> Result<BlockId, NativeError> {
            let block = self.context.append_basic_block(self.current()?.function, "block\0");
            Ok(BlockId(entry_push(&mut self.blocks, block)))
        }

        /// A new block right behind the one being written, which control falls into.
        pub fn block_create_next(&mut self) -> Result<BlockId, NativeError> {
            let written = self.builder.get_insert_block().ok_or_else(|| NativeError::new("no block was begun"))?;
            let block = self.context.insert_basic_block_after(written, "block\0");
            Ok(BlockId(entry_push(&mut self.blocks, block)))
        }

        /// The address of a block of the body being written, for data of the module to name. LLVM inlines no function a
        /// block of which has its address taken, whether anything names it or not.
        pub fn block_address(&mut self, block: BlockId) -> Result<BlockAddressId, NativeError> {
            let block = self.block(block)?;
            // SAFETY: the block is in a function of the module, which owns the address and outlives every use of it
            // here. LangRef defines a block's address only for `indirectbr`, `callbr` and a compare with null, and
            // leaves reading its bits undefined, as a trap's handler does at run time. That relies on the pinned LLVM,
            // which at `-O0` writes the address of the block's label; `trap_records_have_one_format_at_every_level` and
            // each test that runs a trap hold it to that.
            let address = unsafe { block.get_address() };
            let address = address.ok_or_else(|| NativeError::new("the address of an entry block"))?;
            Ok(BlockAddressId(entry_push(&mut self.block_addresses, address)))
        }

        /// Puts the instructions written next at the end of `block`.
        pub fn block_begin(&mut self, block: BlockId) -> Result<(), NativeError> {
            let block = self.block(block)?;
            self.builder.position_at_end(block);
            Ok(())
        }

        /// An argument of `block`, made before any instruction of it; its value is the one `argument_pass` gave on the
        /// edge taken.
        pub fn block_argument(
            &mut self,
            block: BlockId,
            value_type: ValueType,
        ) -> Result<(ArgumentId, ValueId), NativeError> {
            let block = self.block(block)?;
            let value_type = self.basic_type(value_type)?;
            self.slot_builder.position_at_end(block);
            let argument = self.slot_builder.build_phi(value_type, "").map_err(builder_error)?;
            let value = self.value_push(argument.as_basic_value());
            Ok((ArgumentId(entry_push(&mut self.arguments, argument)), value))
        }

        /// Gives `argument` its value on the edge from the block being written, once per edge entering the argument's
        /// block.
        pub fn argument_pass(&mut self, argument: ArgumentId, value: ValueId) -> Result<(), NativeError> {
            let phi = entry_find(&self.arguments, argument.0, "an unknown block argument")?;
            let mut value = self.value(value)?.as_value_ref();
            let from = self.builder.get_insert_block().ok_or_else(|| NativeError::new("an edge from no block"))?;
            let mut from = from.as_mut_ptr();
            // SAFETY: the phi, the value and the block are the live module's, and LLVM reads the one value and the one
            // block before the call returns.
            unsafe { LLVMAddIncoming(phi.as_value_ref(), &raw mut value, &raw mut from, 1) };
            Ok(())
        }

        /// Ends the block with a jump to `target`.
        pub fn jump(&mut self, target: BlockId) -> Result<(), NativeError> {
            let target = self.block(target)?;
            self.builder.build_unconditional_branch(target).map_err(builder_error).map(|_| ())
        }

        /// Ends the block with a jump to `then` when `condition`, an `i1`, is true and to `otherwise` when false.
        pub fn branch(&mut self, condition: ValueId, then: BlockId, otherwise: BlockId) -> Result<(), NativeError> {
            let (condition, then, otherwise) = (self.integer(condition)?, self.block(then)?, self.block(otherwise)?);
            self.builder.build_conditional_branch(condition, then, otherwise).map_err(builder_error).map(|_| ())
        }

        /// The body's parameter at `index`.
        pub fn parameter(&mut self, index: u32) -> Result<ValueId, NativeError> {
            let parameter = self.current()?.function.get_nth_param(index);
            let parameter = parameter.ok_or_else(|| NativeError::new(format!("no parameter {index}")))?;
            Ok(self.value_push(parameter))
        }

        /// An integer constant of `bits`, from the low bits of `value`.
        pub fn integer_constant(&mut self, bits: u32, value: u128) -> Result<ValueId, NativeError> {
            self.lanes_constant(ValueType::Integer(bits), &[value])
        }

        /// The bits of a constant scalar integer of up to 64 bits, `None` for any other value.
        pub fn integer_constant_bits(&self, value: ValueId) -> Result<Option<u64>, NativeError> {
            let BasicValueEnum::IntValue(integer) = self.value(value)? else { return Ok(None) };
            Ok(integer.get_zero_extended_constant())
        }

        /// A constant scalar or vector from the bits of each lane, low bits first, a scalar's as its one lane.
        pub fn lanes_constant(&mut self, value_type: ValueType, lanes: &[u128]) -> Result<ValueId, NativeError> {
            let bits = match (value_type, lanes) {
                (ValueType::Vector(lane, count), lanes) if lanes.len() == count as usize => {
                    let lane = self.integer_type(lane.bits())?;
                    self.operands.clear();
                    for value in lanes {
                        self.operands.push(integer_of_bits(lane, *value).as_value_ref());
                    }
                    self.vector_of_operands()
                }
                (ValueType::Vector(..), _) => return Err(NativeError::new("a constant of too few or too many lanes")),
                (_, [value]) => return self.splat_constant(value_type, *value),
                _ => return Err(NativeError::new("a scalar constant of more than one lane")),
            };
            self.constant_push(value_type, bits)
        }

        /// A constant whose every lane has the bits `value`.
        pub fn splat_constant(&mut self, value_type: ValueType, value: u128) -> Result<ValueId, NativeError> {
            let lane = value_type.lane().ok_or_else(|| NativeError::new("a constant of pointers"))?;
            let bits = integer_of_bits(self.integer_type(lane.bits())?, value);
            let ValueType::Vector(_, lanes) = value_type else { return self.constant_push(value_type, bits.into()) };
            self.operands.clear();
            self.operands.resize(lanes as usize, bits.as_value_ref());
            let bits = self.vector_of_operands();
            self.constant_push(value_type, bits)
        }

        /// The vector whose lanes are the constants `operands` holds.
        fn vector_of_operands(&mut self) -> BasicValueEnum<'context> {
            let count = length_for_c(self.operands.len());
            // SAFETY: the `count` lanes are constants of one type of the live context, and LLVM copies the list of them
            // before the call returns.
            unsafe { BasicValueEnum::new(LLVMConstVector(self.operands.as_mut_ptr(), count)) }
        }

        /// The constant of `value_type` whose lanes have the bits of the integers `bits`.
        fn constant_push(
            &mut self,
            value_type: ValueType,
            bits: BasicValueEnum<'context>,
        ) -> Result<ValueId, NativeError> {
            let Some(Lane::Float(_)) = value_type.lane() else { return Ok(self.value_push(bits)) };
            let target = self.basic_type(value_type)?;
            let value = self.builder.build_bit_cast(bits, target, "").map_err(builder_error)?;
            Ok(self.value_push(value))
        }

        /// The vector's lane at `index`.
        pub fn lane_extract(&mut self, vector: ValueId, index: u32) -> Result<ValueId, NativeError> {
            let index = self.context.i32_type().const_int(u64::from(index), false);
            let BasicValueEnum::VectorValue(vector) = self.value(vector)? else {
                return Err(NativeError::new("a lane of no vector"));
            };
            let lane = self.builder.build_extract_element(vector, index, "").map_err(builder_error)?;
            Ok(self.value_push(lane))
        }

        /// The vector with `value` as its lane at `index`.
        pub fn lane_insert(&mut self, vector: ValueId, value: ValueId, index: u32) -> Result<ValueId, NativeError> {
            let index = self.context.i32_type().const_int(u64::from(index), false);
            let value = self.value(value)?;
            let BasicValueEnum::VectorValue(vector) = self.value(vector)? else {
                return Err(NativeError::new("a lane of no vector"));
            };
            let inserted = self.builder.build_insert_element(vector, value, index, "").map_err(builder_error)?;
            Ok(self.value_push(inserted.into()))
        }

        /// The vector followed by lanes of zero up to `lanes`.
        pub fn lanes_widen(&mut self, value: ValueId, lanes: u32) -> Result<ValueId, NativeError> {
            let BasicValueEnum::VectorValue(vector) = self.value(value)? else {
                return Err(NativeError::new("lanes of no vector"));
            };
            let i32_type = self.context.i32_type();
            self.operands.clear();
            for index in 0..lanes {
                self.operands.push(i32_type.const_int(u64::from(index), false).as_value_ref());
            }
            let mask = self.vector_of_operands().into_vector_value();
            let zero = vector.get_type().const_zero();
            let widened = self.builder.build_shuffle_vector(vector, zero, mask, "").map_err(builder_error)?;
            Ok(self.value_push(widened.into()))
        }

        /// The null pointer, the `.none` of a `?*T`, R-254.
        pub fn pointer_null(&mut self) -> Result<ValueId, NativeError> {
            let null = self.context.ptr_type(AddressSpace::default()).const_null();
            Ok(self.value_push(null.into()))
        }

        /// The address of a function or a global as a pointer value.
        pub fn address(&mut self, address: Address) -> Result<ValueId, NativeError> {
            let pointer = self.address_pointer(address)?;
            Ok(self.value_push(pointer.into()))
        }

        /// `base` plus `offset` bytes, a plain `getelementptr i8` with no `inbounds` or `nuw`, R-348.
        pub fn offset_address(&mut self, base: ValueId, offset: u64) -> Result<ValueId, NativeError> {
            let base = self.pointer(base)?;
            if offset == 0 {
                return Ok(self.value_push(base.into()));
            }
            let index = self.context.i64_type().const_int(offset, false);
            self.element_pointer(self.context.i8_type().as_type_ref(), base, index)
        }

        /// The address of the element at `index`, an `i64`, of elements of `size` bytes from `base`, a plain
        /// `getelementptr` with no `inbounds` or `nuw`, R-348.
        pub fn element_address(&mut self, base: ValueId, index: ValueId, size: u64) -> Result<ValueId, NativeError> {
            let (base, index) = (self.pointer(base)?, self.integer(index)?);
            self.element_pointer(self.bytes_type(size).as_type_ref(), base, index)
        }

        fn element_pointer(
            &mut self,
            element: LLVMTypeRef,
            base: PointerValue<'context>,
            index: IntValue<'context>,
        ) -> Result<ValueId, NativeError> {
            self.current()?;
            let builder = self.builder.as_mut_ptr();
            let mut index = index.as_value_ref();
            // SAFETY: the builder stands in the body `current` found. A GEP over a sized type with one index, which
            // LLVM reads before the call returns, computes an address and reads nothing; whether the address is inside
            // its allocation is the program's to keep, R-325, and no `inbounds` lets LLVM assume it.
            let address = unsafe {
                let address = LLVMBuildGEP2(builder, element, base.as_value_ref(), &raw mut index, 1, c"".as_ptr());
                PointerValue::new(address)
            };
            Ok(self.value_push(address.into()))
        }

        /// Copies `size` bytes from one place to another, the two equal or apart, both at `align`, by `llvm.memcpy`,
        /// which FastISel selects, R-294, but on `wasm64`, where it selects no intrinsic.
        pub fn memory_copy(&mut self, to: ValueId, from: ValueId, size: u64, align: u32) -> Result<(), NativeError> {
            assert!(align.is_power_of_two(), "LLVM takes powers of two as alignments, and not {align}");
            let (to, from) = (self.pointer(to)?, self.pointer(from)?);
            let size = self.context.i64_type().const_int(size, false);
            let is_volatile = self.context.bool_type().const_zero();
            let copy = self.memory_copy_declare()?;
            let operands = [to.as_value_ref(), from.as_value_ref(), size.as_value_ref(), is_volatile.as_value_ref()];
            self.operands.clear();
            self.operands.extend(operands);
            let call = self.call_of_operands(copy.get_type(), copy.as_value_ref())?;
            let align = self.number_attribute(ATTRIBUTE_KINDS.align, align);
            call.add_attribute(AttributeLoc::Param(0), align);
            call.add_attribute(AttributeLoc::Param(1), align);
            Ok(())
        }

        /// `llvm.memcpy` between pointers by an `i64`, looked up by its name once in a module.
        fn memory_copy_declare(&mut self) -> Result<FunctionValue<'context>, NativeError> {
            if let Some(declared) = self.memory_copy_function {
                return Ok(declared);
            }
            let pointer = self.context.ptr_type(AddressSpace::default()).into();
            let overloads = [pointer, pointer, self.context.i64_type().into()];
            let declared =
                Intrinsic::find("llvm.memcpy").and_then(|copy| copy.get_declaration(&self.module, &overloads));
            let declared = declared.ok_or_else(|| NativeError::new("LLVM lacks llvm.memcpy"))?;
            self.memory_copy_function = Some(declared);
            Ok(declared)
        }

        pub fn load(&mut self, value_type: ValueType, place: ValueId, align: u32) -> Result<ValueId, NativeError> {
            self.load_array(value_type, 0, place, align)
        }

        /// Loads `count` values of `value_type` at `place` as one array, 0 for the one value itself.
        pub fn load_array(
            &mut self,
            value_type: ValueType,
            count: u32,
            place: ValueId,
            align: u32,
        ) -> Result<ValueId, NativeError> {
            let loaded_type = self.array_or_value_type(value_type, count)?;
            let place = self.pointer(place)?;
            let loaded = self.builder.build_load(loaded_type, place, "").map_err(builder_error)?;
            if let Some(instruction) = loaded.as_instruction_value() {
                instruction.set_alignment(align).map_err(builder_error)?;
            }
            Ok(self.value_push(loaded))
        }

        pub fn store(&mut self, value: ValueId, place: ValueId, align: u32) -> Result<(), NativeError> {
            let place = self.pointer(place)?;
            let value = self.value(value)?;
            let store = self.builder.build_store(place, value).map_err(builder_error)?;
            store.set_alignment(align).map_err(builder_error)
        }

        /// A stack slot of `size` bytes at the top of the entry block, so it is allocated once at function entry.
        pub fn stack_slot(&mut self, size: u64, align: u32) -> Result<ValueId, NativeError> {
            let entry = self.current()?.entry;
            match entry.get_first_instruction() {
                Some(first) => self.slot_builder.position_before(&first),
                None => self.slot_builder.position_at_end(entry),
            }
            let slot = self.slot_builder.build_alloca(self.bytes_type(size), "").map_err(builder_error)?;
            if let Some(instruction) = slot.as_instruction() {
                instruction.set_alignment(align).map_err(builder_error)?;
            }
            Ok(self.value_push(slot.into()))
        }

        pub fn integer_binary(
            &mut self,
            operation: IntegerOperation,
            left: ValueId,
            right: ValueId,
        ) -> Result<ValueId, NativeError> {
            if self.architecture == Architecture::Wasm64
                && let ValueType::Integer(bits) = self.value_type(left)?
                && bits < WASM_BITS_MIN
            {
                let signed = matches!(
                    operation,
                    IntegerOperation::DivideSigned
                        | IntegerOperation::RemainderSigned
                        | IntegerOperation::ShiftRightArithmetic
                );
                let left = self.integer_resize(left, WASM_BITS_MIN, signed)?;
                let right = self.integer_resize(right, WASM_BITS_MIN, signed)?;
                let result = self.integer_binary(operation, left, right)?;
                return self.integer_resize_unsigned(result, bits);
            }
            let (left, right) = (self.value(left)?, self.value(right)?);
            let builder = &self.builder;
            let result = operand_values!(IntValue, left, right, |left, right| match operation {
                IntegerOperation::Add => builder.build_int_add(left, right, ""),
                IntegerOperation::Subtract => builder.build_int_sub(left, right, ""),
                IntegerOperation::Multiply => builder.build_int_mul(left, right, ""),
                IntegerOperation::DivideUnsigned => builder.build_int_unsigned_div(left, right, ""),
                IntegerOperation::DivideSigned => builder.build_int_signed_div(left, right, ""),
                IntegerOperation::RemainderUnsigned => builder.build_int_unsigned_rem(left, right, ""),
                IntegerOperation::RemainderSigned => builder.build_int_signed_rem(left, right, ""),
                IntegerOperation::ShiftLeft => builder.build_left_shift(left, right, ""),
                IntegerOperation::ShiftRightLogical => builder.build_right_shift(left, right, false, ""),
                IntegerOperation::ShiftRightArithmetic => builder.build_right_shift(left, right, true, ""),
                IntegerOperation::And => builder.build_and(left, right, ""),
                IntegerOperation::Or => builder.build_or(left, right, ""),
                IntegerOperation::Xor => builder.build_xor(left, right, ""),
            })?;
            Ok(self.value_push(result))
        }

        pub fn float_binary(
            &mut self,
            operation: FloatOperation,
            left: ValueId,
            right: ValueId,
        ) -> Result<ValueId, NativeError> {
            let (left, right) = (self.value(left)?, self.value(right)?);
            let builder = &self.builder;
            let result = operand_values!(FloatValue, left, right, |left, right| match operation {
                FloatOperation::Add => builder.build_float_add(left, right, ""),
                FloatOperation::Subtract => builder.build_float_sub(left, right, ""),
                FloatOperation::Multiply => builder.build_float_mul(left, right, ""),
                FloatOperation::Divide => builder.build_float_div(left, right, ""),
            })?;
            Ok(self.value_push(result))
        }

        /// The value with its sign bit flipped, a NaN's too.
        pub fn float_negate(&mut self, value: ValueId) -> Result<ValueId, NativeError> {
            let value = self.value(value)?;
            let builder = &self.builder;
            let result = operand_values!(FloatValue, value, value, |value, _same| builder.build_float_neg(value, ""))?;
            Ok(self.value_push(result))
        }

        /// `left * right + addend`, rounded once, by `llvm.fma`; only where `has_fused_multiply_add`.
        pub fn float_multiply_add(&mut self, operands: [ValueId; 3]) -> Result<ValueId, NativeError> {
            if !self.has_fused_multiply_add() {
                return Err(NativeError::new("a fused multiply-add the target has not, R-042"));
            }
            let operand_type = self.value(operands[0])?.get_type();
            self.intrinsic_call("llvm.fma", operand_type, &operands).map(|value| self.value_push(value))
        }

        /// The intrinsic `name`, overloaded on `overload` when it is, declared once.
        fn intrinsic_declare(
            &mut self,
            name: &'static str,
            overload: Option<BasicTypeEnum<'context>>,
        ) -> Result<FunctionValue<'context>, NativeError> {
            let declared = self.intrinsics.iter().find(|(held, on, _)| *held == name && *on == overload);
            if let Some((_, _, declaration)) = declared {
                return Ok(*declaration);
            }
            let intrinsic = Intrinsic::find(name).ok_or_else(|| NativeError::new(format!("LLVM lacks {name}")))?;
            let declaration = intrinsic
                .get_declaration(&self.module, overload.as_slice())
                .ok_or_else(|| NativeError::new(format!("{name} has no declaration")))?;
            self.intrinsics.push((name, overload, declaration));
            Ok(declaration)
        }

        /// A call of an intrinsic overloaded on one type.
        fn intrinsic_call(
            &mut self,
            name: &'static str,
            overload: BasicTypeEnum<'context>,
            operands: &[ValueId],
        ) -> Result<BasicValueEnum<'context>, NativeError> {
            let declaration = self.intrinsic_declare(name, Some(overload))?;
            let call = self.call_build(declaration.get_type(), declaration.as_value_ref(), operands)?;
            call.try_as_basic_value().basic().ok_or_else(|| NativeError::new("a call that returns nothing"))
        }

        /// The wrapped result and the `i1`, one per lane, that is true when the exact result does not fit, through
        /// LLVM's intrinsic, which FastISel selects for a scalar, R-294, but on `wasm64`, where it selects none.
        pub fn integer_overflow(
            &mut self,
            operation: OverflowOperation,
            left: ValueId,
            right: ValueId,
        ) -> Result<(ValueId, ValueId), NativeError> {
            let operand_type = self.value(left)?.get_type();
            let pair = self.intrinsic_call(operation.llvm(), operand_type, &[left, right])?.into_struct_value();
            Ok((self.member_push(pair, 0)?, self.member_push(pair, 1)?))
        }

        /// An `i1`, one per lane, true when the predicate holds.
        pub fn compare(&mut self, predicate: Predicate, left: ValueId, right: ValueId) -> Result<ValueId, NativeError> {
            let (left, right) = (self.value(left)?, self.value(right)?);
            let (builder, predicate) = (&self.builder, predicate.llvm());
            let result = match (left, right) {
                (BasicValueEnum::PointerValue(left), BasicValueEnum::PointerValue(right)) => {
                    builder.build_int_compare(predicate, left, right, "").map_err(builder_error)?.into()
                }
                _ => operand_values!(IntValue, left, right, |left, right| builder
                    .build_int_compare(predicate, left, right, ""))?,
            };
            Ok(self.value_push(result))
        }

        /// An `i1`, one per lane, true when the float compare holds.
        pub fn float_compare(
            &mut self,
            predicate: FloatCompare,
            left: ValueId,
            right: ValueId,
        ) -> Result<ValueId, NativeError> {
            let (left, right) = (self.value(left)?, self.value(right)?);
            let (builder, predicate) = (&self.builder, predicate.llvm());
            let result = operand_values!(FloatValue, left, right, |left, right| builder
                .build_float_compare(predicate, left, right, ""))?;
            Ok(self.value_push(result))
        }

        /// `then` where `condition`, an `i1`, is true and `otherwise` where false, lane by lane for vectors.
        pub fn select(
            &mut self,
            condition: ValueId,
            then: ValueId,
            otherwise: ValueId,
        ) -> Result<ValueId, NativeError> {
            let (condition, then, otherwise) = (self.value(condition)?, self.value(then)?, self.value(otherwise)?);
            let selected = match condition {
                BasicValueEnum::VectorValue(condition) => self.builder.build_select(condition, then, otherwise, ""),
                BasicValueEnum::IntValue(condition) => self.builder.build_select(condition, then, otherwise, ""),
                _ => return Err(NativeError::new("a select by no condition")),
            }
            .map_err(builder_error)?;
            Ok(self.value_push(selected))
        }

        /// The value's bits as another type of as many; between a pointer and an integer of 64 bits, its address.
        pub fn bit_cast(&mut self, value: ValueId, target: ValueType) -> Result<ValueId, NativeError> {
            let (value, target) = (self.value(value)?, self.basic_type(target)?);
            let cast = match (value, target) {
                (BasicValueEnum::PointerValue(pointer), BasicTypeEnum::IntType(integer)) => {
                    self.builder.build_ptr_to_int(pointer, integer, "").map(Into::into)
                }
                (BasicValueEnum::IntValue(integer), BasicTypeEnum::PointerType(pointer)) => {
                    self.builder.build_int_to_ptr(integer, pointer, "").map(Into::into)
                }
                _ => self.builder.build_bit_cast(value, target, ""),
            }
            .map_err(builder_error)?;
            Ok(self.value_push(cast))
        }

        /// `value`, each lane at `bits`: truncated when narrower, extended by its sign or with zeros when wider, itself
        /// when equal.
        pub fn integer_resize(&mut self, value: ValueId, bits: u32, signed: bool) -> Result<ValueId, NativeError> {
            let from_type = self.value_type(value)?;
            let Some(Lane::Integer(from)) = from_type.lane() else {
                return Err(NativeError::new("an integer operand that is no integer"));
            };
            if bits == from {
                return Ok(value);
            }
            // `wasm64`'s FastISel truncates from 32 bits and more alone, R-294.
            if self.architecture == Architecture::Wasm64
                && from_type == ValueType::Integer(from)
                && bits < from
                && from < WASM_BITS_MIN
            {
                let widened = self.integer_resize_unsigned(value, WASM_BITS_MIN)?;
                return self.integer_resize_unsigned(widened, bits);
            }
            let target = self.basic_type(from_type.with_lane(Lane::Integer(bits)))?;
            let resized = cast_value!(self.value(value)?, IntValue, target, IntType, |value, target| if bits < from {
                self.builder.build_int_truncate(value, target, "")
            } else if signed {
                self.builder.build_int_s_extend(value, target, "")
            } else {
                self.builder.build_int_z_extend(value, target, "")
            })?;
            Ok(self.value_push(resized))
        }

        /// `integer_resize` of an unsigned value, or of one that only narrows.
        pub fn integer_resize_unsigned(&mut self, value: ValueId, bits: u32) -> Result<ValueId, NativeError> {
            let is_signed = false;
            self.integer_resize(value, bits, is_signed)
        }

        /// `value`, each lane a float of `bits`, rounded to nearest even when narrower.
        pub fn float_resize(&mut self, value: ValueId, bits: u32) -> Result<ValueId, NativeError> {
            let from_type = self.value_type(value)?;
            let Some(Lane::Float(from)) = from_type.lane() else {
                return Err(NativeError::new("a float operand that is no float"));
            };
            if bits == from {
                return Ok(value);
            }
            let target = self.basic_type(from_type.with_lane(Lane::Float(bits)))?;
            let resized =
                cast_value!(self.value(value)?, FloatValue, target, FloatType, |value, target| if bits < from {
                    self.builder.build_float_trunc(value, target, "")
                } else {
                    self.builder.build_float_ext(value, target, "")
                })?;
            Ok(self.value_push(resized))
        }

        /// Each integer lane as a float of `bits`, rounded to nearest even.
        pub fn integer_to_float(&mut self, value: ValueId, signed: bool, bits: u32) -> Result<ValueId, NativeError> {
            let target = self.basic_type(self.value_type(value)?.with_lane(Lane::Float(bits)))?;
            let float = cast_value!(self.value(value)?, IntValue, target, FloatType, |value, target| if signed {
                self.builder.build_signed_int_to_float(value, target, "")
            } else {
                self.builder.build_unsigned_int_to_float(value, target, "")
            })?;
            Ok(self.value_push(float))
        }

        /// Each float lane as an integer of `bits`, rounded toward zero; poison for a lane the integer cannot hold, so
        /// the caller has checked every one.
        pub fn float_to_integer(&mut self, value: ValueId, signed: bool, bits: u32) -> Result<ValueId, NativeError> {
            let target = self.basic_type(self.value_type(value)?.with_lane(Lane::Integer(bits)))?;
            let integer = cast_value!(self.value(value)?, FloatValue, target, IntType, |value, target| if signed {
                self.builder.build_float_to_signed_int(value, target, "")
            } else {
                self.builder.build_float_to_unsigned_int(value, target, "")
            })?;
            Ok(self.value_push(integer))
        }

        /// Refuses an atomic of anything but an integer of whole bytes or a pointer, and one wider than the target does
        /// without a lock, R-333; the type's size is its alignment.
        fn atomic_align(&self, value_type: ValueType) -> Result<u32, NativeError> {
            let bits = match value_type {
                ValueType::Pointer => POINTER_BYTES * 8,
                ValueType::Integer(bits) if bits >= 8 && bits.is_power_of_two() => bits,
                _ => return Err(NativeError::new("an atomic of neither an integer of whole bytes nor a pointer")),
            };
            let widest = self.architecture.atomic_bits_max();
            if bits > widest {
                return Err(NativeError::new(format!(
                    "an atomic of {bits} bits on {:?}, whose widest without a lock has {widest}, R-333",
                    self.architecture
                )));
            }
            Ok(bits / 8)
        }

        pub fn atomic_load(
            &mut self,
            value_type: ValueType,
            place: ValueId,
            ordering: Ordering,
        ) -> Result<ValueId, NativeError> {
            let align = self.atomic_align(value_type)?;
            let loaded = self.load(value_type, place, align)?;
            if let Some(instruction) = self.value(loaded)?.as_instruction_value() {
                instruction.set_atomic_ordering(ordering.llvm()).map_err(builder_error)?;
            }
            Ok(loaded)
        }

        pub fn atomic_store(&mut self, value: ValueId, place: ValueId, ordering: Ordering) -> Result<(), NativeError> {
            let align = self.atomic_align(self.value_type(value)?)?;
            let (place, value) = (self.pointer(place)?, self.value(value)?);
            let store = self.builder.build_store(place, value).map_err(builder_error)?;
            store.set_alignment(align).map_err(builder_error)?;
            store.set_atomic_ordering(ordering.llvm()).map_err(builder_error)
        }

        /// Stores the update of the value at `place` with `value` and gives the one it held.
        pub fn atomic_update(
            &mut self,
            update: AtomicUpdate,
            place: ValueId,
            value: ValueId,
            ordering: Ordering,
        ) -> Result<ValueId, NativeError> {
            let value_type = self.value_type(value)?;
            self.atomic_align(value_type)?;
            if value_type == ValueType::Pointer && update != AtomicUpdate::Exchange {
                return Err(NativeError::new("an atomic update of a pointer other than an exchange"));
            }
            self.current()?;
            let (place, value) = (self.pointer(place)?, self.value(value)?);
            // SAFETY: the builder stands in the body `current` found, `place` is a pointer and `value` an integer or
            // for an exchange a pointer of this module's context, which is what `atomicrmw` takes, and it returns
            // `value`'s type.
            let held = unsafe {
                BasicValueEnum::new(llvm_sys::core::LLVMBuildAtomicRMW(
                    self.builder.as_mut_ptr(),
                    update.llvm(),
                    place.as_value_ref(),
                    value.as_value_ref(),
                    ordering.llvm().into(),
                    0,
                ))
            };
            Ok(self.value_push(held))
        }

        /// Stores `desired` at `place` when the value there is `expected`, and gives the one it held and an `i1` true
        /// when it stored; a `weak` one may fail though they are equal.
        pub fn atomic_compare_exchange(
            &mut self,
            place: ValueId,
            [expected, desired]: [ValueId; 2],
            [success, failure]: [Ordering; 2],
            weak: bool,
        ) -> Result<(ValueId, ValueId), NativeError> {
            let value_type = self.value_type(expected)?;
            self.atomic_align(value_type)?;
            let failure_releases = matches!(failure, Ordering::Release | Ordering::AcquireRelease);
            if self.value_type(desired)? != value_type || failure_releases {
                return Err(NativeError::new("a compare exchange of two types, or whose failure releases"));
            }
            self.current()?;
            let (place, expected, desired) = (self.pointer(place)?, self.value(expected)?, self.value(desired)?);
            // SAFETY: the builder stands in the body `current` found, `place` is a pointer, `expected` and `desired`
            // are one integer or pointer type of this module's context and the failure ordering is one LLVM takes; the
            // result is the `cmpxchg` whose weak flag is set, a struct of that type and an `i1`.
            let pair = unsafe {
                let exchange = llvm_sys::core::LLVMBuildAtomicCmpXchg(
                    self.builder.as_mut_ptr(),
                    place.as_value_ref(),
                    expected.as_value_ref(),
                    desired.as_value_ref(),
                    success.llvm().into(),
                    failure.llvm().into(),
                    0,
                );
                llvm_sys::core::LLVMSetWeak(exchange, i32::from(weak));
                BasicValueEnum::new(exchange).into_struct_value()
            };
            Ok((self.member_push(pair, 0)?, self.member_push(pair, 1)?))
        }

        /// Orders the thread's atomics around it; a relaxed one orders nothing and writes nothing.
        pub fn fence(&mut self, ordering: Ordering) -> Result<(), NativeError> {
            if ordering == Ordering::Relaxed {
                return Ok(());
            }
            self.builder.build_fence(ordering.llvm(), false, "").map_err(builder_error).map(|_| ())
        }

        /// Ends the block and the run of the thread at `llvm.trap`, marked `nomerge`, R-121, so no two traps share one.
        pub fn trap(&mut self) -> Result<(), NativeError> {
            let declaration = self.intrinsic_declare("llvm.trap", None)?;
            let call = self.call_build(declaration.get_type(), declaration.as_value_ref(), &[])?;
            call.add_attribute(AttributeLoc::Function, self.flag_attribute(ATTRIBUTE_KINDS.nomerge));
            self.unreachable()
        }

        /// Ends the block where what stands last never returns.
        pub fn unreachable(&mut self) -> Result<(), NativeError> {
            self.builder.build_unreachable().map_err(builder_error).map(|_| ())
        }

        /// Writes assembly without operands that has an effect, so no pass removes it or merges it with another's; it is
        /// all FastISel selects of assembly.
        pub fn assembly(&mut self, text: &str) -> Result<(), NativeError> {
            let call_type = self.context.void_type().fn_type(&[], false);
            let (has_effect, aligns_stack, unwinds) = (1, 0, 0);
            // SAFETY: the type is the live context's and has no operands for constraints to name; LLVM copies `text`
            // before the call returns.
            let assembly = unsafe {
                LLVMGetInlineAsm(
                    call_type.as_type_ref(),
                    text.as_ptr().cast::<c_char>(),
                    text.len(),
                    c"".as_ptr(),
                    0,
                    has_effect,
                    aligns_stack,
                    LLVMInlineAsmDialect::LLVMInlineAsmDialectATT,
                    unwinds,
                )
            };
            let call = self.call_build(call_type, assembly, &[])?;
            call.add_attribute(AttributeLoc::Function, self.flag_attribute(ATTRIBUTE_KINDS.nomerge));
            Ok(())
        }

        fn flag_attribute(&self, kind: u32) -> Attribute {
            self.context.create_enum_attribute(kind, 0)
        }

        /// A call of `callee`, a function, a pointer to one or assembly of `function_type`.
        fn call_build(
            &mut self,
            function_type: FunctionType<'context>,
            callee: LLVMValueRef,
            arguments: &[ValueId],
        ) -> Result<CallSiteValue<'context>, NativeError> {
            self.operands.clear();
            for argument in arguments {
                let argument = self.value(*argument)?;
                self.operands.push(argument.as_value_ref());
            }
            self.call_of_operands(function_type, callee)
        }

        /// `call_build` with the arguments `operands` holds.
        fn call_of_operands(
            &mut self,
            function_type: FunctionType<'context>,
            callee: LLVMValueRef,
        ) -> Result<CallSiteValue<'context>, NativeError> {
            self.current()?;
            // SAFETY: the builder stands in the body `current` found, the type, the callee and the arguments are the
            // live module's, and LLVM reads the arguments before the call returns; what it gives is a call.
            unsafe {
                Ok(CallSiteValue::new(LLVMBuildCall2(
                    self.builder.as_mut_ptr(),
                    function_type.as_type_ref(),
                    callee,
                    self.operands.as_mut_ptr(),
                    length_for_c(self.operands.len()),
                    c"".as_ptr(),
                )))
            }
        }

        /// A direct call, marked `notail`, so no frame the crash report needs is dropped, R-208.
        pub fn call(&mut self, function: FunctionId, arguments: &[ValueId]) -> Result<Option<ValueId>, NativeError> {
            let function = self.function(function)?;
            let call = self.call_build(function.get_type(), function.as_value_ref(), arguments)?;
            call.set_tail_call_kind(LLVMTailCallKind::LLVMTailCallKindNoTail);
            Ok(call.try_as_basic_value().basic().map(|value| self.value_push(value)))
        }

        /// Ends the block with a call that replaces the frame and gives the function its result, R-390: `musttail`,
        /// which LLVM keeps at every level, of `callee`, a pointer to a nya function of the caller's parameters and
        /// result.
        pub fn tail_call(&mut self, callee: ValueId, arguments: &[ValueId]) -> Result<(), NativeError> {
            let function_type = self.current()?.function.get_type();
            let call = self.indirect_call_build(callee, function_type, arguments)?;
            call.set_tail_call_kind(LLVMTailCallKind::LLVMTailCallKindMustTail);
            self.tail_calls += 1;
            let result = call.try_as_basic_value().basic().map(|value| self.value_push(value));
            self.return_value(result)
        }

        /// A call through `callee`, a pointer to a nya function of these parameters and result, by nya's convention and
        /// marked `notail` as `call` is. Where it `passes_environment`, the last argument is a closure's environment, in
        /// the register of LLVM's `nest`, r10 on x86_64, x15 on aarch64 and t2 on riscv64, which a callee that reads
        /// none ignores.
        pub fn call_value(
            &mut self,
            callee: ValueId,
            parameters: &[ValueType],
            result: Option<ValueType>,
            arguments: &[ValueId],
            passes_environment: bool,
        ) -> Result<Option<ValueId>, NativeError> {
            let function_type = self.function_type(parameters, result)?;
            let call = self.indirect_call_build(callee, function_type, arguments)?;
            if passes_environment {
                call.add_attribute(
                    AttributeLoc::Param(call.count_arguments() - 1),
                    self.flag_attribute(ATTRIBUTE_KINDS.nest),
                );
            }
            Ok(call.try_as_basic_value().basic().map(|value| self.value_push(value)))
        }

        /// A call through `callee`, `notail` until its caller says otherwise.
        fn indirect_call_build(
            &mut self,
            callee: ValueId,
            function_type: FunctionType<'context>,
            arguments: &[ValueId],
        ) -> Result<CallSiteValue<'context>, NativeError> {
            let callee = self.pointer(callee)?;
            let call = self.call_build(function_type, callee.as_value_ref(), arguments)?;
            call.set_tail_call_kind(LLVMTailCallKind::LLVMTailCallKindNoTail);
            Ok(call)
        }

        /// A call of `callee` by the C calling convention, one argument for each parameter of its prototype, which
        /// appends its results to `results`, R-303; `notail`, as every call.
        pub fn call_c(
            &mut self,
            callee: CCallee<'_>,
            arguments: &[ValueId],
            results: &mut Vec<ValueId>,
        ) -> Result<(), NativeError> {
            let CCallee { address, prototype } = callee;
            let function_type = self.function_type_c(prototype)?;
            let call = self.indirect_call_build(address, function_type, arguments)?;
            self.c_attributes_add(prototype, &prototype.parameters, |location, attribute| {
                call.add_attribute(location, attribute);
            });
            let Some(returned) = call.try_as_basic_value().basic() else { return Ok(()) };
            if prototype.results.len() <= 1 {
                results.push(self.value_push(returned));
                return Ok(());
            }
            let BasicValueEnum::StructValue(returned) = returned else {
                return Err(NativeError::new("several results in no struct"));
            };
            for index in 0..prototype.results.len() as u32 {
                results.push(self.member_push(returned, index)?);
            }
            Ok(())
        }

        fn extension_attribute(&self, extension: Extension) -> Option<Attribute> {
            let kind = match extension {
                Extension::None => return None,
                Extension::Zero => ATTRIBUTE_KINDS.zeroext,
                Extension::Sign => ATTRIBUTE_KINDS.signext,
            };
            Some(self.flag_attribute(kind))
        }

        /// Ends the block with a return of `value`, or of nothing.
        pub fn return_value(&mut self, value: Option<ValueId>) -> Result<(), NativeError> {
            let value = value.map(|value| self.value(value)).transpose()?;
            let returned = value.as_ref().map(|value| value as &dyn BasicValue<'context>);
            self.builder.build_return(returned).map_err(builder_error).map(|_| ())
        }

        /// Ends the block with a return of `values`, several as one struct of them.
        pub fn return_values(&mut self, values: &[ValueId]) -> Result<(), NativeError> {
            if values.len() <= 1 {
                return self.return_value(values.first().copied());
            }
            self.member_types.clear();
            for value in values {
                let value = self.value(*value)?;
                self.member_types.push(value.get_type().as_type_ref());
            }
            let is_packed = false;
            let mut returned = self.struct_type_of_members(is_packed).get_poison();
            for (index, value) in (0..).zip(values) {
                let value = self.value(*value)?;
                let inserted = self.builder.build_insert_value(returned, value, index, "").map_err(builder_error)?;
                returned = inserted.into_struct_value();
            }
            self.builder.build_return(Some(&returned)).map_err(builder_error).map(|_| ())
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::{Arc, Mutex};

        use harness::jobs::{Executor, ThreadExecutor, lock};

        use super::*;

        fn host_emit(write: impl FnOnce(&mut ModuleWriter<'_>) -> Result<(), NativeError>) -> Emitted {
            object_emit(
                "facade_test",
                &TargetOptions::host(),
                EmitOptions { verify: true, text: true, ..EmitOptions::default() },
                write,
            )
            .expect("the module emits")
        }

        #[test]
        fn empty_module_emits_an_object() {
            let emitted = host_emit(|_| Ok(()));
            assert!(!emitted.object.is_empty());
            assert!(emitted.text.is_some_and(|text| text.contains("facade_test")));
        }

        #[test]
        fn constant_global_places_pointer_at_relocation() {
            let emitted = host_emit(|writer| {
                let text = writer.constant_global(b"hi\0", &[], 1)?;
                writer.constant_global(&[0; 16], &[(0, Address::Global(text))], 8)?;
                Ok(())
            });
            let text = emitted.text.expect("text was asked");
            assert!(text.contains("c\"hi\\00\""), "{text}");
            assert!(text.contains("<{ ptr, [8 x i8] }>"), "{text}");
        }

        /// A call through a constant's address, which the IR may hold, needs a symbol that the call reaches without an
        /// offset where a relocation carries none, AArch64's on Windows.
        #[test]
        fn a_call_through_a_constants_address_has_an_object_on_every_target() {
            for triple in ["x86_64-w64-windows-gnu", "aarch64-unknown-linux-gnu", "aarch64-w64-windows-gnu"] {
                for optimization in [Optimization::None, Optimization::Less, Optimization::Default] {
                    let options = EmitOptions { verify: true, optimization, ..EmitOptions::default() };
                    let target = TargetOptions { triple: triple.to_owned() };
                    let emitted = object_emit("facade_test", &target, options, |writer| {
                        let caller = writer.function_declare("caller", &[], None)?;
                        writer.constant_global(b"before\0\0", &[], 8)?;
                        let text = writer.constant_global(b"text\0", &[], 1)?;
                        writer.function_body_begin(caller)?;
                        let callee = writer.address(Address::Global(text))?;
                        writer.call_value(callee, &[], None, &[], false)?;
                        writer.return_value(None)
                    });
                    assert_eq!(emitted.err(), None, "{triple} at {optimization:?}");
                }
            }
        }

        /// With LLVM's arena on, a worker that goes from target to target and level to level, some of its modules
        /// refused, writes each object as a thread that does nothing else.
        #[test]
        fn a_thread_that_changes_targets_writes_equal_objects() {
            crate::llvm_arena::arena_test_enable();
            const TRIPLES: [&str; 9] = [
                "x86_64-unknown-linux-gnu",
                "aarch64-unknown-linux-gnu",
                "riscv64-unknown-linux-gnu",
                "aarch64-unknown-linux-android",
                "x86_64-unknown-linux-android",
                "riscv64-unknown-linux-android",
                "x86_64-w64-windows-gnu",
                "aarch64-w64-windows-gnu",
                "wasm64-unknown-unknown",
            ];
            let emit = |triple: &str, optimization: Optimization, refuses: bool| {
                let options = EmitOptions { verify: true, optimization, ..EmitOptions::default() };
                let target = TargetOptions { triple: triple.to_owned() };
                let word = ValueType::Integer(64);
                let wide = ValueType::Vector(Lane::Float(32), 4);
                object_emit("facade_test", &target, options, |writer| {
                    let sum = writer.function_declare("sum", &[word, word], Some(word))?;
                    let lanes = writer.function_declare("lanes", &[wide], Some(wide))?;
                    writer.function_body_begin(sum)?;
                    let (left, right) = (writer.parameter(0)?, writer.parameter(1)?);
                    let product = writer.integer_binary(IntegerOperation::Multiply, left, right)?;
                    let total = writer.integer_binary(IntegerOperation::Add, product, right)?;
                    writer.return_value(Some(total))?;
                    if refuses {
                        return Err(NativeError::new("refused"));
                    }
                    writer.function_body_begin(lanes)?;
                    let lane = writer.parameter(0)?;
                    writer.return_value(Some(lane))
                })
            };
            for round in 0..4 {
                for triple in TRIPLES {
                    for optimization in [Optimization::None, Optimization::Less, Optimization::Default] {
                        if round == 2 {
                            assert!(emit(triple, optimization, true).is_err());
                        }
                        for _ in 0..=round {
                            let here = emit(triple, optimization, false).expect("the module emits").object;
                            let slot = Arc::new(Mutex::new(None));
                            let kept = slot.clone();
                            ThreadExecutor::new(1).run(Box::new(move |spawner| {
                                spawner.spawn(Box::new(move |_| {
                                    *lock(&kept) = Some(emit(triple, optimization, false));
                                }));
                            }));
                            let alone = lock(&slot).take().expect("the thread ran");
                            assert!(here == alone.expect("the module emits").object, "{triple} at {optimization:?}");
                        }
                    }
                }
            }
        }

        #[test]
        fn calls_are_notail_and_carry_no_poison_flags() {
            let emitted = host_emit(|writer| {
                let callee = writer.function_declare("callee", &[ValueType::Integer(32)], None)?;
                let caller = writer.function_declare("caller", &[ValueType::Integer(32)], None)?;
                writer.function_body_begin(caller)?;
                let argument = writer.parameter(0)?;
                let sum = writer.integer_binary(IntegerOperation::Add, argument, argument)?;
                writer.call(callee, &[sum])?;
                writer.return_value(None)
            });
            let text = emitted.text.expect("text was asked");
            assert!(text.contains("notail call void @callee"), "{text}");
            for flag in ["nsw", "nuw", "inbounds", "noundef", "noalias"] {
                assert!(!text.contains(flag), "{flag} in {text}");
            }
        }

        /// `callee` adds its argument to itself and `caller` calls it; the module's views at `optimization`.
        fn passes_emit(optimization: Optimization) -> PassedModule {
            let options = EmitOptions { verify: true, passes: true, optimization, ..EmitOptions::default() };
            let integer = ValueType::Integer(32);
            let emitted = object_emit("facade_test", &TargetOptions::host(), options, |writer| {
                let callee = writer.function_declare("callee", &[integer], Some(integer))?;
                let caller = writer.function_declare("caller", &[integer], Some(integer))?;
                writer.function_declare("elsewhere", &[integer], None)?;
                writer.function_body_begin(callee)?;
                let argument = writer.parameter(0)?;
                let sum = writer.integer_binary(IntegerOperation::Add, argument, argument)?;
                writer.return_value(Some(sum))?;
                writer.function_body_begin(caller)?;
                let argument = writer.parameter(0)?;
                let result = writer.call(callee, &[argument])?;
                writer.return_value(result)
            });
            emitted.expect("the module emits").passes.expect("both sides were asked")
        }

        #[test]
        fn both_sides_of_the_passes_are_kept_per_defined_function() {
            for optimization in [Optimization::None, Optimization::Less, Optimization::Default] {
                let passes = passes_emit(optimization);
                assert_eq!(passes, passes_emit(optimization), "the views are the same on every run");
                for side in [&passes.before, &passes.after] {
                    let symbols: Vec<&str> = side.iter().map(|function| function.symbol.as_str()).collect();
                    assert_eq!(symbols, ["callee", "caller"], "a declaration has no body to show");
                }
                for function in &passes.before {
                    let before = &function.text;
                    assert!(before.contains("entry:"), "a block shows its name: {before}");
                    assert!(passes.text_before.contains(before.trim()), "{before} in {}", passes.text_before);
                }
                let before = &passes.before[1].text;
                assert!(before.contains("call i32 @callee"), "{before}");
                let after = &passes.after[1].text;
                assert_eq!(after.contains("call i32 @callee"), optimization == Optimization::None, "{after}");
            }
        }

        /// The `-O2` LLVM IR of `add`, whose overflow trap `trap_write` writes, and of `total`, which calls it in a loop.
        fn checked_loop(trap_write: impl Fn(&mut ModuleWriter<'_>, BlockId) -> Result<(), NativeError>) -> String {
            let options = EmitOptions { text: true, optimization: Optimization::Default, ..EmitOptions::default() };
            let word = ValueType::Integer(32);
            let emitted = object_emit("facade_test", &TargetOptions::host(), options, |writer| {
                let add = writer.function_declare("add", &[word, word], Some(word))?;
                writer.function_body_begin(add)?;
                let (left, right) = (writer.parameter(0)?, writer.parameter(1)?);
                let (sum, overflowed) = writer.integer_overflow(OverflowOperation::AddSigned, left, right)?;
                let (trap, proceed) = (writer.block_create()?, writer.block_create()?);
                writer.branch(overflowed, trap, proceed)?;
                writer.block_begin(trap)?;
                trap_write(writer, trap)?;
                writer.trap()?;
                writer.block_begin(proceed)?;
                writer.return_value(Some(sum))?;

                let total = writer.function_declare("total", &[word], Some(word))?;
                writer.function_body_begin(total)?;
                let bound = writer.parameter(0)?;
                let (again, done) = (writer.block_create()?, writer.block_create()?);
                let (sum_pass, sum) = writer.block_argument(again, word)?;
                let zero = writer.integer_constant(32, 0)?;
                writer.argument_pass(sum_pass, zero)?;
                writer.jump(again)?;
                writer.block_begin(again)?;
                let next = writer.call(add, &[sum, bound])?.expect("`add` returns a sum");
                writer.argument_pass(sum_pass, next)?;
                let is_below = writer.compare(Predicate::LessSigned, next, bound)?;
                writer.branch(is_below, again, done)?;
                writer.block_begin(done)?;
                writer.return_value(Some(next))
            });
            emitted.expect("the module emits").text.expect("text was asked")
        }

        #[test]
        fn assembly_leaves_a_function_inlinable_and_the_address_of_its_block_does_not() {
            const CALL: &str = "call i32 @add(";
            let recorded = checked_loop(|writer, _| writer.assembly("# trap"));
            assert!(!recorded.contains(CALL), "{recorded}");
            assert_eq!(recorded.matches("asm sideeffect \"# trap\"").count(), 2, "each copy has its own: {recorded}");
            let addressed = checked_loop(|writer, trap| writer.block_address(trap).map(|_| ()));
            assert!(addressed.contains(CALL), "LLVM inlines it now, so `-O2` may name blocks too: {addressed}");
        }

        #[test]
        fn blocks_carry_their_arguments_on_each_edge() {
            let emitted = host_emit(|writer| {
                let function =
                    writer.function_declare("sum", &[ValueType::Integer(64)], Some(ValueType::Integer(64)))?;
                writer.function_body_begin(function)?;
                let bound = writer.parameter(0)?;
                let zero = writer.integer_constant(64, 0)?;
                let one = writer.integer_constant(64, 1)?;
                let (body, done) = (writer.block_create()?, writer.block_create()?);
                let (argument, index) = writer.block_argument(body, ValueType::Integer(64))?;
                writer.argument_pass(argument, zero)?;
                writer.jump(body)?;
                writer.block_begin(body)?;
                let next = writer.integer_binary(IntegerOperation::Add, index, one)?;
                let more = writer.compare(Predicate::LessUnsigned, next, bound)?;
                writer.argument_pass(argument, next)?;
                writer.branch(more, body, done)?;
                writer.block_begin(done)?;
                writer.return_value(Some(next))
            });
            let text = emitted.text.expect("text was asked");
            assert!(text.contains("phi i64 [ 0, %entry ]"), "{text}");
            assert!(text.contains("br i1 "), "{text}");
        }

        #[test]
        fn an_object_is_the_same_with_and_without_the_text() {
            let integer = ValueType::Integer(64);
            for optimization in [Optimization::None, Optimization::Less, Optimization::Default] {
                let [with, without] = [true, false].map(|text| {
                    let options = EmitOptions { verify: true, text, optimization, ..EmitOptions::default() };
                    let emitted = object_emit("facade_test", &TargetOptions::host(), options, |writer| {
                        let function = writer.function_declare("divide", &[integer, integer], Some(integer))?;
                        writer.function_body_begin(function)?;
                        let (dividend, divisor) = (writer.parameter(0)?, writer.parameter(1)?);
                        let zero = writer.integer_constant(64, 0)?;
                        let is_zero = writer.compare(Predicate::Equal, divisor, zero)?;
                        let (trap, proceed) = (writer.block_create()?, writer.block_create()?);
                        writer.branch(is_zero, trap, proceed)?;
                        writer.block_begin(trap)?;
                        writer.trap()?;
                        writer.block_begin(proceed)?;
                        let quotient = writer.integer_binary(IntegerOperation::DivideUnsigned, dividend, divisor)?;
                        writer.return_value(Some(quotient))
                    });
                    emitted.expect("the module emits").object
                });
                assert!(with == without, "{optimization:?}");
            }
        }

        #[test]
        fn riscv64_is_rv64gc_with_the_lp64d_abi() {
            let target = TargetOptions { triple: "riscv64-unknown-linux-gnu".to_owned() };
            let emitted = object_emit(
                "facade_test",
                &target,
                EmitOptions { verify: true, text: true, ..EmitOptions::default() },
                |writer| {
                    let function = writer.function_declare("half", &[ValueType::Integer(64)], None)?;
                    writer.function_body_begin(function)?;
                    writer.return_value(None)
                },
            )
            .expect("the module emits");
            let text = emitted.text.expect("text was asked");
            assert!(text.contains("!\"target-abi\", !\"lp64d\""), "{text}");
            // ELF64's e_flags: EF_RISCV_RVC is 0x1 and EF_RISCV_FLOAT_ABI_DOUBLE 0x4.
            let flags = u32::from_le_bytes(emitted.object[48..52].try_into().expect("an ELF64 header"));
            assert_eq!(flags & 0x5, 0x5, "e_flags {flags:#x}");
        }

        #[test]
        fn fast_isel_everywhere_but_riscv64() {
            for (triple, fast_isel) in [
                ("x86_64-pc-linux-gnu", true),
                ("aarch64-apple-darwin", true),
                ("arm64-apple-macosx", true),
                ("wasm64-unknown-unknown", true),
                ("riscv64-unknown-linux-gnu", false),
            ] {
                let architecture = Architecture::of_triple(triple).expect("an R-012 architecture");
                assert_eq!(architecture.fast_isel(), fast_isel, "{triple}");
            }
        }

        /// One function on `triple` multiplying two integers of `bits` with the overflow check and calling another with
        /// the result, and what FastISel handed on.
        fn fallbacks_of(triple: &str, bits: u32) -> Fallbacks {
            let target = TargetOptions { triple: triple.to_owned() };
            object_emit("facade_test", &target, EmitOptions { verify: true, ..EmitOptions::default() }, |writer| {
                let integer = ValueType::Integer(bits);
                let callee = writer.function_declare("callee", &[ValueType::Pointer, integer], None)?;
                let caller = writer.function_declare("caller", &[ValueType::Pointer, integer], None)?;
                writer.function_body_begin(caller)?;
                let (context, value) = (writer.parameter(0)?, writer.parameter(1)?);
                let (product, overflowed) =
                    writer.integer_overflow(OverflowOperation::MultiplyUnsigned, value, value)?;
                let (trap, proceed) = (writer.block_create()?, writer.block_create()?);
                writer.branch(overflowed, trap, proceed)?;
                writer.block_begin(trap)?;
                writer.trap()?;
                writer.block_begin(proceed)?;
                writer.call(callee, &[context, product])?;
                writer.return_value(None)
            })
            .expect("the module emits")
            .fallbacks
        }

        #[test]
        fn fallbacks_are_counted_and_windows_argument_lowering_apart() {
            for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-w64-windows-gnu"] {
                assert_eq!(fallbacks_of(triple, 64), Fallbacks::default(), "{triple} selects 64 bits fast");
                assert!(fallbacks_of(triple, 128).counted > 0, "{triple} hands 128 bits to SelectionDAG");
                assert_eq!(fallbacks_of(triple, 128).apart, 0, "{triple} sets none apart");
            }
            let windows = "x86_64-w64-windows-gnu";
            assert_eq!(fallbacks_of(windows, 64), Fallbacks { counted: 0, apart: 1 });
            let wide = fallbacks_of(windows, 128);
            assert!(wide.counted > 0 && wide.apart == 1, "{wide:?}");
            assert_eq!(fallbacks_of("riscv64-unknown-linux-gnu", 128), Fallbacks::default(), "riscv64 has no FastISel");
        }

        #[test]
        fn a_tail_calls_fallback_counts_apart() {
            for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "wasm64-unknown-unknown"] {
                let target = TargetOptions { triple: triple.to_owned() };
                let options = EmitOptions { verify: true, ..EmitOptions::default() };
                let emitted = object_emit("facade_test", &target, options, |writer| {
                    let function = writer.function_declare("again", &[ValueType::Pointer], None)?;
                    writer.function_body_begin(function)?;
                    let callee = writer.parameter(0)?;
                    writer.tail_call(callee, &[callee])
                })
                .expect("the module emits");
                assert_eq!(emitted.fallbacks, Fallbacks { counted: 0, apart: 1 }, "{triple}");
            }
        }

        #[test]
        fn diagnostics_keep_the_first_error_and_count_only_fallback_remarks() {
            let mut diagnostics =
                Diagnostics { arguments_fall_back: false, fallbacks: Fallbacks::default(), calls: 0, error: None };
            diagnostics.record(LLVMDiagnosticSeverity::LLVMDSError, c"first");
            diagnostics.record(LLVMDiagnosticSeverity::LLVMDSError, c"second");
            diagnostics.record(LLVMDiagnosticSeverity::LLVMDSWarning, c"FastISel missed");
            diagnostics.record(LLVMDiagnosticSeverity::LLVMDSRemark, c"16 stack bytes in function");
            diagnostics.record(LLVMDiagnosticSeverity::LLVMDSRemark, c"FastISel didn't lower all arguments: void ()");
            assert_eq!(diagnostics.error.as_deref(), Some("first"));
            assert_eq!(diagnostics.fallbacks_with(1), Fallbacks { counted: 1, apart: 0 });
            for _ in 0..3 {
                diagnostics.record(LLVMDiagnosticSeverity::LLVMDSRemark, c"FastISel missed call (in function: f)");
            }
            assert_eq!(diagnostics.fallbacks_with(2), Fallbacks { counted: 2, apart: 2 }, "one is no tail call's");
        }

        #[test]
        fn linked_llvm_is_the_pinned_release() {
            let (major, minor, patch) = inkwell::support::get_llvm_version();
            let pin = format!("\nllvm = \"{major}.{minor}.{patch}\"\n");
            assert!(include_str!("../../../benches/budgets.toml").contains(&pin), "budgets.toml [tools] pins{pin}");
        }

        #[test]
        fn architecture_outside_r012_is_refused() {
            let target = TargetOptions { triple: "mips64-unknown-linux-gnu".to_owned() };
            let error = object_emit("facade_test", &target, EmitOptions::default(), |_| Ok(())).expect_err("refused");
            assert!(error.message.contains("mips64-unknown-linux-gnu"), "{error}");
            assert!(error.message.contains("outside x86_64, aarch64, riscv64 and wasm64"), "{error}");
        }

        #[test]
        fn unknown_handles_are_errors() {
            let result = object_emit("facade_test", &TargetOptions::host(), EmitOptions::default(), |writer| {
                writer.call(FunctionId(7), &[]).map(|_| ())
            });
            assert!(result.is_err());
        }

        #[test]
        fn elements_and_slots_past_4_gib_keep_their_size() {
            const SIZE: u64 = (1 << 32) + 16;
            let emitted = host_emit(|writer| {
                let parameters = [ValueType::Pointer, ValueType::Integer(64)];
                let function = writer.function_declare("large", &parameters, Some(ValueType::Pointer))?;
                writer.function_body_begin(function)?;
                let (base, index) = (writer.parameter(0)?, writer.parameter(1)?);
                let element = writer.element_address(base, index, SIZE)?;
                let slot = writer.stack_slot(SIZE, 8)?;
                writer.memory_copy(slot, element, SIZE, 8)?;
                writer.return_value(Some(element))
            });
            let text = emitted.text.expect("text was asked");
            assert!(text.contains(&format!("getelementptr [{SIZE} x i8], ptr %0, i64 %1")), "{text}");
            assert!(text.contains(&format!("alloca [{SIZE} x i8]")), "{text}");
            assert!(text.contains(&format!("i64 {SIZE}, i1 false")), "{text}");
        }
    }
}
