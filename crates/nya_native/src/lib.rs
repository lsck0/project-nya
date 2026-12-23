//! The one crate where `unsafe` is allowed, COMPILER_SPEC, Source layout, each part behind a feature of its own: the
//! safe LLVM facade, `llvm`, the clang facade, `clang`, the crash funnel's signal handler, `signal`, and the grammar's
//! compiled parser, `tree_sitter`, so a fuzz build that reaches no backend builds without LLVM.

#[cfg(feature = "clang")]
pub mod c_abi;

#[cfg(feature = "llvm")]
pub use llvm::*;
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

    // `signal.c`, built by `build.rs`. Every one is safe to call: none takes a pointer or asks anything of its caller.
    unsafe extern "C" {
        safe fn nya_signals_watch() -> c_int;
        safe fn nya_signals_release();
        safe fn nya_signal_wait() -> c_int;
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
            match nya_signals_watch() {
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

    /// Blocks the calling thread, one of its own, until a signal stops another under a `SignalWatch`, and returns the
    /// signal's name; `None` when the wait itself fails.
    pub fn signal_wait() -> Option<&'static str> {
        let name = nya_signal_name(nya_signal_wait());
        if name.is_null() {
            return None;
        }
        // SAFETY: `nya_signal_name` returns null or a string literal, NUL-terminated and live for the process.
        unsafe { CStr::from_ptr(name) }.to_str().ok()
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
    //! module alone. Every call goes through `inkwell`; the two TargetMachine switches `inkwell` lacks, FastISel and
    //! GlobalISel, R-294, call `llvm_sys` directly.
    //!
    //! A module is written inside `object_emit`'s closure, which owns the LLVM context for its run, so one module per
    //! job of `jobs::map` costs one context and nothing is shared between threads.

    use std::cell::RefCell;
    use std::ffi::{CStr, c_void};
    use std::fmt;
    use std::num::NonZeroU32;
    use std::sync::Once;

    use inkwell::attributes::{Attribute, AttributeLoc};
    use inkwell::basic_block::BasicBlock;
    use inkwell::builder::Builder;
    use inkwell::context::Context;
    use inkwell::intrinsics::Intrinsic;
    use inkwell::module::{FlagBehavior, Linkage, Module};
    use inkwell::targets::{
        CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine, TargetMachineOptions, TargetTriple,
    };
    use inkwell::types::{
        ArrayType, AsTypeRef, BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType, IntType,
    };
    use inkwell::values::{
        BasicMetadataValueEnum, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, GlobalValue, IntValue,
        PhiValue, PointerValue, UnnamedAddress,
    };
    use inkwell::{AddressSpace, IntPredicate, OptimizationLevel};

    use llvm_sys::LLVMDiagnosticSeverity;
    use llvm_sys::core::{
        LLVMContextSetDiagnosticHandler, LLVMDisposeMessage, LLVMGetDiagInfoDescription, LLVMGetDiagInfoSeverity,
    };
    use llvm_sys::prelude::LLVMDiagnosticInfoRef;

    /// The widest integer a value may have, R-347's `u128` and `s128`.
    pub const INTEGER_BITS_MAX: u32 = 128;
    /// Every target is 64-bit, R-012.
    pub const POINTER_BYTES: u32 = 8;

    /// What the facade failed at: an LLVM error or a handle the facade did not give out.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct NativeError {
        pub message: String,
    }

    impl NativeError {
        fn new(message: impl Into<String>) -> Self {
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

    /// A register-sized value LLVM holds, R-294: an integer of 1 to 128 bits or a pointer.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum ValueType {
        Integer(u32),
        Pointer,
    }

    /// How a C parameter or result narrower than its register is widened in it, as clang classifies a C scalar.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Extension {
        None,
        Zero,
        Sign,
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

    /// The arithmetic `llvm.*.with.overflow` intrinsics check, each on FastISel's list, R-294.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum OverflowOperation {
        AddUnsigned,
        AddSigned,
        SubtractUnsigned,
        SubtractSigned,
        MultiplyUnsigned,
        MultiplySigned,
    }

    impl OverflowOperation {
        fn intrinsic_name(self) -> &'static str {
            match self {
                Self::AddUnsigned => "llvm.uadd.with.overflow",
                Self::AddSigned => "llvm.sadd.with.overflow",
                Self::SubtractUnsigned => "llvm.usub.with.overflow",
                Self::SubtractSigned => "llvm.ssub.with.overflow",
                Self::MultiplyUnsigned => "llvm.umul.with.overflow",
                Self::MultiplySigned => "llvm.smul.with.overflow",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Predicate {
        Equal,
        NotEqual,
        LessUnsigned,
        LessOrEqualUnsigned,
        GreaterUnsigned,
        GreaterOrEqualUnsigned,
        LessSigned,
        LessOrEqualSigned,
        GreaterSigned,
        GreaterOrEqualSigned,
    }

    impl Predicate {
        fn llvm(self) -> IntPredicate {
            match self {
                Self::Equal => IntPredicate::EQ,
                Self::NotEqual => IntPredicate::NE,
                Self::LessUnsigned => IntPredicate::ULT,
                Self::LessOrEqualUnsigned => IntPredicate::ULE,
                Self::GreaterUnsigned => IntPredicate::UGT,
                Self::GreaterOrEqualUnsigned => IntPredicate::UGE,
                Self::LessSigned => IntPredicate::SLT,
                Self::LessOrEqualSigned => IntPredicate::SLE,
                Self::GreaterSigned => IntPredicate::SGT,
                Self::GreaterOrEqualSigned => IntPredicate::SGE,
            }
        }
    }

    /// A function the module declares or defines.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct FunctionId(pub u32);

    /// A global of the module: read-only data.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct GlobalId(pub u32);

    /// A value of the function being written; the table restarts at each `body_begin`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct ValueId(pub u32);

    /// A block of the function being written; the table restarts at each `body_begin`, the entry block first.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct BlockId(pub u32);

    /// An argument of a block, `BlockId`'s, whose value each edge into it gives; the table restarts at each
    /// `body_begin`.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct ArgumentId(pub u32);

    /// Something with an address: a function or a global.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Address {
        Function(FunctionId),
        Global(GlobalId),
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

        /// The `generic` CPU's features: riscv64 is RV64GC, since its `generic` CPU alone is soft-float RV64I.
        fn features(self) -> &'static str {
            match self {
                Self::Riscv64 => "+m,+a,+f,+d,+c",
                Self::X86_64 | Self::Aarch64 | Self::Wasm64 => "",
            }
        }

        /// The ABI set on the TargetMachine and as the module flag `target-abi`, where the triple's default is not it.
        fn abi(self) -> Option<&'static str> {
            match self {
                Self::Riscv64 => Some("lp64d"),
                Self::X86_64 | Self::Aarch64 | Self::Wasm64 => None,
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
        /// Returns the module's LLVM IR text, which a backend test scans for attributes and flags, R-348.
        pub text: bool,
    }

    /// An object file's bytes and, when asked, its module's LLVM IR as text.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct Emitted {
        pub object: Vec<u8>,
        pub text: Option<String>,
    }

    static TARGETS_INITIALIZE: Once = Once::new();

    /// The LLVM targets R-012 needs, initialized once per process on the first code generation request.
    fn targets_initialize() {
        TARGETS_INITIALIZE.call_once(|| {
            let config = InitializationConfig::default();
            Target::initialize_x86(&config);
            Target::initialize_aarch64(&config);
            Target::initialize_riscv(&config);
            Target::initialize_webassembly(&config);
        });
    }

    /// A TargetMachine at `-O0` for the `generic` CPU of the triple's architecture, R-069 and R-294: FastISel where the
    /// architecture has it, GlobalISel off everywhere, since AArch64 defaults to GlobalISel at `-O0`;
    /// position-independent code in the small code model.
    fn target_machine_create(target: &TargetOptions) -> Result<(TargetMachine, Architecture), NativeError> {
        let architecture = target.architecture()?;
        targets_initialize();
        let triple = TargetTriple::create(&target.triple);
        let llvm_target = Target::from_triple(&triple)
            .map_err(|error| NativeError::new(format!("target {}: {}", target.triple, error.to_string_lossy())))?;
        let mut options = TargetMachineOptions::new()
            .set_cpu("generic")
            .set_features(architecture.features())
            .set_level(OptimizationLevel::None)
            .set_reloc_mode(RelocMode::PIC)
            .set_code_model(CodeModel::Small);
        if let Some(abi) = architecture.abi() {
            options = options.set_abi(abi);
        }
        let machine = llvm_target
            .create_target_machine_from_options(&triple, options)
            .ok_or_else(|| NativeError::new(format!("target {}: LLVM made no TargetMachine", target.triple)))?;
        // SAFETY: the pointer is the live TargetMachine `machine` owns, and both calls only set a flag on it.
        unsafe {
            llvm_sys::target_machine::LLVMSetTargetMachineFastISel(
                machine.as_mut_ptr(),
                i32::from(architecture.fast_isel()),
            );
            llvm_sys::target_machine::LLVMSetTargetMachineGlobalISel(machine.as_mut_ptr(), 0);
        }
        Ok((machine, architecture))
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
        let (machine, architecture) = target_machine_create(target)?;
        // Declared before the context, which holds its address, so it is dropped after it.
        let errors = ErrorsReported::default();
        let context = Context::create();
        errors.watch(&context);
        let module = context.create_module(name);
        module.set_source_file_name(name);
        module.set_triple(&machine.get_triple());
        module.set_data_layout(&machine.get_target_data().get_data_layout());
        if let Some(abi) = architecture.abi() {
            module.add_metadata_flag("target-abi", FlagBehavior::Error, context.metadata_string(abi));
        }
        let mut writer = ModuleWriter {
            context: &context,
            builder: context.create_builder(),
            slot_builder: context.create_builder(),
            module,
            functions: Vec::new(),
            globals: Vec::new(),
            values: Vec::new(),
            blocks: Vec::new(),
            arguments: Vec::new(),
            current: None,
        };
        write(&mut writer)?;
        if options.verify {
            writer
                .module
                .verify()
                .map_err(|error| NativeError::new(format!("LLVM verifier: {}", error.to_string_lossy())))?;
        }
        let text = options.text.then(|| writer.module.print_to_string().to_string());
        let buffer = machine
            .write_to_memory_buffer(&writer.module, FileType::Object)
            .map_err(|error| NativeError::new(format!("LLVM code generation: {}", error.to_string_lossy())))?;
        if let Some(message) = errors.0.borrow().first() {
            return Err(NativeError::new(format!("LLVM code generation: {message}")));
        }
        Ok(Emitted { object: buffer.as_slice().to_vec(), text })
    }

    /// The errors LLVM reports to its context and not to its caller: the emission of an object goes on past one, prints
    /// it by default, and returns an object that is wrong.
    #[derive(Default)]
    struct ErrorsReported(RefCell<Vec<String>>);

    impl ErrorsReported {
        /// Has `context` report here from now on; `self` must outlive it.
        fn watch(&self, context: &Context) {
            // SAFETY: `raw` is the live context's, and `error_keep` reads `self` back as what it is given here.
            unsafe {
                LLVMContextSetDiagnosticHandler(
                    context.raw(),
                    Some(error_keep),
                    std::ptr::from_ref(self).cast_mut().cast::<c_void>(),
                );
            }
        }
    }

    /// LLVM's diagnostic handler of `ErrorsReported::watch`; a warning or a remark is no failure and is dropped.
    extern "C" fn error_keep(diagnostic: LLVMDiagnosticInfoRef, errors: *mut c_void) {
        // SAFETY: LLVM gives the live diagnostic it reports, its description a C string `LLVMDisposeMessage` frees,
        // and `errors` is the `ErrorsReported` given to `watch`, which outlives the context, on its one thread.
        unsafe {
            if LLVMGetDiagInfoSeverity(diagnostic) != LLVMDiagnosticSeverity::LLVMDSError {
                return;
            }
            let description = LLVMGetDiagInfoDescription(diagnostic);
            let message = CStr::from_ptr(description).to_string_lossy().into_owned();
            LLVMDisposeMessage(description);
            (*errors.cast::<ErrorsReported>()).0.borrow_mut().push(message);
        }
    }

    /// The function a body is being written into.
    struct Current<'context> {
        function: FunctionValue<'context>,
        entry: BasicBlock<'context>,
    }

    /// One LLVM module being written; every LLVM value it makes stays in its tables, named by handles.
    pub struct ModuleWriter<'context> {
        context: &'context Context,
        builder: Builder<'context>,
        /// Places stack slots at the top of the entry block, ahead of the body's instructions.
        slot_builder: Builder<'context>,
        module: Module<'context>,
        functions: Vec<FunctionValue<'context>>,
        globals: Vec<GlobalValue<'context>>,
        values: Vec<BasicValueEnum<'context>>,
        blocks: Vec<BasicBlock<'context>>,
        arguments: Vec<PhiValue<'context>>,
        current: Option<Current<'context>>,
    }

    impl<'context> ModuleWriter<'context> {
        fn integer_type(&self, bits: u32) -> Result<IntType<'context>, NativeError> {
            match NonZeroU32::new(bits) {
                Some(width) if bits <= INTEGER_BITS_MAX => {
                    self.context.custom_width_int_type(width).map_err(|error| NativeError::new(error.to_owned()))
                }
                _ => Err(NativeError::new(format!("an integer of {bits} bits"))),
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
                ValueType::Pointer => Ok(self.context.ptr_type(AddressSpace::default()).into()),
            }
        }

        fn function_type(
            &self,
            parameters: &[ValueType],
            result: Option<ValueType>,
        ) -> Result<FunctionType<'context>, NativeError> {
            let parameters: Vec<BasicMetadataTypeEnum<'context>> = parameters
                .iter()
                .map(|parameter| self.basic_type(*parameter).map(Into::into))
                .collect::<Result<_, _>>()?;
            Ok(match result {
                Some(result) => self.basic_type(result)?.fn_type(&parameters, false),
                None => self.context.void_type().fn_type(&parameters, false),
            })
        }

        fn function(&self, function: FunctionId) -> Result<FunctionValue<'context>, NativeError> {
            self.functions.get(function.0 as usize).copied().ok_or_else(|| NativeError::new("an unknown function"))
        }

        fn value(&self, value: ValueId) -> Result<BasicValueEnum<'context>, NativeError> {
            self.values.get(value.0 as usize).copied().ok_or_else(|| NativeError::new("an unknown value"))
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

        fn current(&self) -> Result<&Current<'context>, NativeError> {
            self.current.as_ref().ok_or_else(|| NativeError::new("an instruction outside a function body"))
        }

        fn value_push(&mut self, value: BasicValueEnum<'context>) -> ValueId {
            self.values.push(value);
            ValueId((self.values.len() - 1) as u32)
        }

        fn address_pointer(&self, address: Address) -> Result<PointerValue<'context>, NativeError> {
            match address {
                Address::Function(function) => Ok(self.function(function)?.as_global_value().as_pointer_value()),
                Address::Global(global) => self
                    .globals
                    .get(global.0 as usize)
                    .map(|global| global.as_pointer_value())
                    .ok_or_else(|| NativeError::new("an unknown global")),
            }
        }

        /// Declares a function, defined later by `body_begin` or imported from another object. It carries
        /// `no-builtins`, so LLVM recognizes no library function in a definition and infers no attribute for a C
        /// declaration of `write`'s name and type, R-294.
        pub fn function_declare(
            &mut self,
            name: &str,
            parameters: &[ValueType],
            result: Option<ValueType>,
        ) -> Result<FunctionId, NativeError> {
            let function_type = self.function_type(parameters, result)?;
            let function = self.module.add_function(name, function_type, Some(Linkage::External));
            let no_builtins = self.context.create_string_attribute("no-builtins", "");
            function.add_attribute(AttributeLoc::Function, no_builtins);
            self.functions.push(function);
            Ok(FunctionId((self.functions.len() - 1) as u32))
        }

        /// A read-only global holding `bytes`, a pointer to `target` written over the eight bytes at each relocation's
        /// offset; private, its address insignificant, so equal data may share one copy.
        pub fn constant_global(
            &mut self,
            bytes: &[u8],
            relocations: &[(u32, Address)],
            align: u32,
        ) -> Result<GlobalId, NativeError> {
            let mut parts: Vec<BasicValueEnum<'context>> = Vec::with_capacity(relocations.len() * 2 + 1);
            let mut position = 0usize;
            for (offset, target) in relocations {
                let offset = *offset as usize;
                let run = bytes.get(position..offset).ok_or_else(|| NativeError::new("a relocation out of order"))?;
                if !run.is_empty() {
                    parts.push(self.context.const_string(run, false).into());
                }
                parts.push(self.address_pointer(*target)?.into());
                position = offset + POINTER_BYTES as usize;
            }
            let tail = bytes.get(position..).ok_or_else(|| NativeError::new("a relocation past the constant's end"))?;
            if !tail.is_empty() || parts.is_empty() {
                parts.push(self.context.const_string(tail, false).into());
            }
            let value = self.context.const_struct(&parts, true);
            let global = self.module.add_global(value.get_type(), Some(AddressSpace::default()), "");
            global.set_initializer(&value);
            global.set_constant(true);
            global.set_linkage(Linkage::Private);
            global.set_unnamed_address(UnnamedAddress::Global);
            global.set_alignment(align);
            self.globals.push(global);
            Ok(GlobalId((self.globals.len() - 1) as u32))
        }

        /// Starts the body of a declared function; its values restart from zero.
        pub fn body_begin(&mut self, function: FunctionId) -> Result<(), NativeError> {
            let function = self.function(function)?;
            let entry = self.context.append_basic_block(function, "entry");
            self.builder.position_at_end(entry);
            self.values.clear();
            self.blocks.clear();
            self.blocks.push(entry);
            self.arguments.clear();
            self.current = Some(Current { function, entry });
            Ok(())
        }

        fn block(&self, block: BlockId) -> Result<BasicBlock<'context>, NativeError> {
            self.blocks.get(block.0 as usize).copied().ok_or_else(|| NativeError::new("an unknown block"))
        }

        /// A new block after the body's others; instructions still go where they went.
        pub fn block_create(&mut self) -> Result<BlockId, NativeError> {
            let block = self.context.append_basic_block(self.current()?.function, "block");
            self.blocks.push(block);
            Ok(BlockId((self.blocks.len() - 1) as u32))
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
            self.arguments.push(argument);
            let value = self.value_push(argument.as_basic_value());
            Ok((ArgumentId((self.arguments.len() - 1) as u32), value))
        }

        /// Gives `argument` its value on the edge from the block being written, once per edge entering the argument's
        /// block.
        pub fn argument_pass(&mut self, argument: ArgumentId, value: ValueId) -> Result<(), NativeError> {
            let phi = self.arguments.get(argument.0 as usize).copied();
            let phi = phi.ok_or_else(|| NativeError::new("an unknown block argument"))?;
            let value = self.value(value)?;
            let from = self.builder.get_insert_block().ok_or_else(|| NativeError::new("an edge from no block"))?;
            phi.add_incoming(&[(&value as &dyn BasicValue<'context>, from)]);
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
            let parameter = self
                .current()?
                .function
                .get_nth_param(index)
                .ok_or_else(|| NativeError::new(format!("no parameter {index}")))?;
            Ok(self.value_push(parameter))
        }

        /// An integer constant of `bits`, from the low bits of `value`.
        pub fn integer_constant(&mut self, bits: u32, value: u128) -> Result<ValueId, NativeError> {
            let integer_type = self.integer_type(bits)?;
            let words = [value as u64, (value >> 64) as u64];
            Ok(self.value_push(integer_type.const_int_arbitrary_precision(&words).into()))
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
            // SAFETY: a GEP over `i8` with one constant index computes an address and reads nothing; whether the
            // address is inside its allocation is the program's to keep, R-325, and no `inbounds` lets LLVM assume it.
            let address =
                unsafe { self.builder.build_gep(self.context.i8_type(), base, &[index], "") }.map_err(builder_error)?;
            Ok(self.value_push(address.into()))
        }

        /// The address of the element at `index`, an `i64`, of elements of `size` bytes from `base`, a plain
        /// `getelementptr` with no `inbounds` or `nuw`, R-348.
        pub fn element_address(&mut self, base: ValueId, index: ValueId, size: u64) -> Result<ValueId, NativeError> {
            let (base, index) = (self.pointer(base)?, self.integer(index)?);
            let element = self.bytes_type(size);
            // SAFETY: a GEP over a sized array type with one index computes an address and reads nothing; whether the
            // address is inside its allocation is the program's to keep, R-325, and no `inbounds` lets LLVM assume it.
            let address = unsafe { self.builder.build_gep(element, base, &[index], "") }.map_err(builder_error)?;
            Ok(self.value_push(address.into()))
        }

        /// Copies `size` bytes from one place to another, the two equal or apart, both at `align`, by `llvm.memcpy`,
        /// which FastISel selects, R-294.
        pub fn memory_copy(&mut self, to: ValueId, from: ValueId, size: u64, align: u32) -> Result<(), NativeError> {
            let (to, from) = (self.pointer(to)?, self.pointer(from)?);
            let size = self.context.i64_type().const_int(size, false);
            self.builder.build_memcpy(to, align, from, align, size).map_err(builder_error).map(|_| ())
        }

        pub fn load(&mut self, value_type: ValueType, place: ValueId, align: u32) -> Result<ValueId, NativeError> {
            let place = self.pointer(place)?;
            let loaded = self.builder.build_load(self.basic_type(value_type)?, place, "").map_err(builder_error)?;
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
            let (left, right) = (self.integer(left)?, self.integer(right)?);
            let builder = &self.builder;
            let result = match operation {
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
            }
            .map_err(builder_error)?;
            Ok(self.value_push(result.into()))
        }

        /// The wrapped result and the `i1` that is true when the exact result does not fit.
        pub fn integer_overflow(
            &mut self,
            operation: OverflowOperation,
            left: ValueId,
            right: ValueId,
        ) -> Result<(ValueId, ValueId), NativeError> {
            let (left, right) = (self.integer(left)?, self.integer(right)?);
            let name = operation.intrinsic_name();
            let intrinsic = Intrinsic::find(name).ok_or_else(|| NativeError::new(format!("LLVM lacks {name}")))?;
            let declaration = intrinsic
                .get_declaration(&self.module, &[left.get_type().into()])
                .ok_or_else(|| NativeError::new(format!("{name} has no declaration")))?;
            let call = self.builder.build_call(declaration, &[left.into(), right.into()], "").map_err(builder_error)?;
            let pair = call_result(call)?.into_struct_value();
            let wrapped = self.builder.build_extract_value(pair, 0, "").map_err(builder_error)?;
            let overflowed = self.builder.build_extract_value(pair, 1, "").map_err(builder_error)?;
            Ok((self.value_push(wrapped), self.value_push(overflowed)))
        }

        /// An `i1`, true when the predicate holds.
        pub fn compare(&mut self, predicate: Predicate, left: ValueId, right: ValueId) -> Result<ValueId, NativeError> {
            let (left, right) = (self.value(left)?, self.value(right)?);
            let result = match (left, right) {
                (BasicValueEnum::IntValue(left), BasicValueEnum::IntValue(right)) => {
                    self.builder.build_int_compare(predicate.llvm(), left, right, "")
                }
                (BasicValueEnum::PointerValue(left), BasicValueEnum::PointerValue(right)) => {
                    self.builder.build_int_compare(predicate.llvm(), left, right, "")
                }
                _ => return Err(NativeError::new("a compare of two kinds of value")),
            }
            .map_err(builder_error)?;
            Ok(self.value_push(result.into()))
        }

        /// `value` at `bits`: truncated when narrower, extended by its sign or with zeros when wider, itself when
        /// equal.
        pub fn integer_resize(&mut self, value: ValueId, bits: u32, signed: bool) -> Result<ValueId, NativeError> {
            let value = self.integer(value)?;
            let from = value.get_type().get_bit_width();
            let target = self.integer_type(bits)?;
            let resized = if bits < from {
                self.builder.build_int_truncate(value, target, "")
            } else if bits > from && signed {
                self.builder.build_int_s_extend(value, target, "")
            } else if bits > from {
                self.builder.build_int_z_extend(value, target, "")
            } else {
                Ok(value)
            }
            .map_err(builder_error)?;
            Ok(self.value_push(resized.into()))
        }

        /// Ends the run of the thread at `llvm.trap` when `condition`, an `i1`, is true; code after it runs when false.
        pub fn trap_when(&mut self, condition: ValueId) -> Result<(), NativeError> {
            let condition = self.integer(condition)?;
            let function = self.current()?.function;
            let trap = self.context.append_basic_block(function, "trap");
            let proceed = self.context.append_basic_block(function, "proceed");
            self.builder.build_conditional_branch(condition, trap, proceed).map_err(builder_error)?;
            self.builder.position_at_end(trap);
            self.trap()?;
            self.builder.position_at_end(proceed);
            Ok(())
        }

        /// Ends the block and the run of the thread at `llvm.trap`.
        pub fn trap(&mut self) -> Result<(), NativeError> {
            let intrinsic = Intrinsic::find("llvm.trap").ok_or_else(|| NativeError::new("LLVM lacks llvm.trap"))?;
            let declaration =
                intrinsic.get_declaration(&self.module, &[]).ok_or_else(|| NativeError::new("llvm.trap undeclared"))?;
            self.builder.build_call(declaration, &[], "").map_err(builder_error)?;
            self.builder.build_unreachable().map_err(builder_error).map(|_| ())
        }

        fn arguments(&self, arguments: &[ValueId]) -> Result<Vec<BasicMetadataValueEnum<'context>>, NativeError> {
            arguments.iter().map(|argument| self.value(*argument).map(Into::into)).collect()
        }

        /// A direct call, marked `notail`, so no frame the crash report needs is dropped, R-208.
        pub fn call(&mut self, function: FunctionId, arguments: &[ValueId]) -> Result<Option<ValueId>, NativeError> {
            let function = self.function(function)?;
            let arguments = self.arguments(arguments)?;
            let call = self.builder.build_call(function, &arguments, "").map_err(builder_error)?;
            call.set_tail_call_kind(inkwell::values::LLVMTailCallKind::LLVMTailCallKindNoTail);
            Ok(call.try_as_basic_value().basic().map(|value| self.value_push(value)))
        }

        /// A call through `callee`, a pointer to a nya function of these parameters and result, by nya's convention and
        /// marked `notail` as `call` is.
        pub fn call_value(
            &mut self,
            callee: ValueId,
            parameters: &[ValueType],
            result: Option<ValueType>,
            arguments: &[ValueId],
        ) -> Result<Option<ValueId>, NativeError> {
            self.call_c(callee, parameters, result, arguments, &[], Extension::None)
        }

        /// A call through `callee` by the C calling convention, each narrow argument and the result widened as
        /// `extensions` and `result_extension` say, R-303's scalar cases; `notail`, as every call.
        pub fn call_c(
            &mut self,
            callee: ValueId,
            parameters: &[ValueType],
            result: Option<ValueType>,
            arguments: &[ValueId],
            extensions: &[Extension],
            result_extension: Extension,
        ) -> Result<Option<ValueId>, NativeError> {
            let callee = self.pointer(callee)?;
            let function_type = self.function_type(parameters, result)?;
            let arguments = self.arguments(arguments)?;
            let call =
                self.builder.build_indirect_call(function_type, callee, &arguments, "").map_err(builder_error)?;
            call.set_tail_call_kind(inkwell::values::LLVMTailCallKind::LLVMTailCallKindNoTail);
            for (index, extension) in extensions.iter().enumerate() {
                if let Some(attribute) = self.extension_attribute(*extension) {
                    call.add_attribute(AttributeLoc::Param(index as u32), attribute);
                }
            }
            if let Some(attribute) = self.extension_attribute(result_extension) {
                call.add_attribute(AttributeLoc::Return, attribute);
            }
            Ok(call.try_as_basic_value().basic().map(|value| self.value_push(value)))
        }

        fn extension_attribute(&self, extension: Extension) -> Option<Attribute> {
            let name = match extension {
                Extension::None => return None,
                Extension::Zero => "zeroext",
                Extension::Sign => "signext",
            };
            Some(self.context.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0))
        }

        /// Ends the block with a return of `value`, or of nothing.
        pub fn return_value(&mut self, value: Option<ValueId>) -> Result<(), NativeError> {
            match value {
                Some(value) => {
                    let value = self.value(value)?;
                    self.builder.build_return(Some(&value as &dyn BasicValue<'context>))
                }
                None => self.builder.build_return(None),
            }
            .map_err(builder_error)?;
            Ok(())
        }
    }

    fn call_result(call: CallSiteValue<'_>) -> Result<BasicValueEnum<'_>, NativeError> {
        call.try_as_basic_value().basic().ok_or_else(|| NativeError::new("a call that returns nothing"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn host_emit(write: impl FnOnce(&mut ModuleWriter<'_>) -> Result<(), NativeError>) -> Emitted {
            object_emit("facade_test", &TargetOptions::host(), EmitOptions { verify: true, text: true }, write)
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

        #[test]
        fn calls_are_notail_and_carry_no_poison_flags() {
            let emitted = host_emit(|writer| {
                let callee = writer.function_declare("callee", &[ValueType::Integer(32)], None)?;
                let caller = writer.function_declare("caller", &[ValueType::Integer(32)], None)?;
                writer.body_begin(caller)?;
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

        #[test]
        fn blocks_carry_their_arguments_on_each_edge() {
            let emitted = host_emit(|writer| {
                let function =
                    writer.function_declare("sum", &[ValueType::Integer(64)], Some(ValueType::Integer(64)))?;
                writer.body_begin(function)?;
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
        fn elements_and_slots_past_4_gib_keep_their_size() {
            const SIZE: u64 = (1 << 32) + 16;
            let emitted = host_emit(|writer| {
                let parameters = [ValueType::Pointer, ValueType::Integer(64)];
                let function = writer.function_declare("large", &parameters, Some(ValueType::Pointer))?;
                writer.body_begin(function)?;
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

        #[test]
        fn riscv64_is_rv64gc_with_the_lp64d_abi() {
            let target = TargetOptions { triple: "riscv64-unknown-linux-gnu".to_owned() };
            let emitted = object_emit("facade_test", &target, EmitOptions { verify: true, text: true }, |writer| {
                let function = writer.function_declare("half", &[ValueType::Integer(64)], None)?;
                writer.body_begin(function)?;
                writer.return_value(None)
            })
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
    }
}
