//! The report of a trap, R-121, the temporary `emitted_trap_handler`: the record of each trap a module writes, and the
//! default handler that reads them, which an output holds once. From a failed check to the line it prints:
//!
//! 1. `Traps::trap_write` writes a trap: a block of its own that is one illegal instruction, and a record,
//!    `TrapRecord`, of that instruction's address and the line to print.
//! 2. The linker gathers the records of every module in one section, `RecordSection`.
//! 3. `TrapReport::install_write`: a function that runs before `main` has the system call the handler for an illegal
//!    instruction, and on Linux keeps what stood there before, the previous handler.
//! 4. `TrapReport::handler_write`: the handler reads the instruction's address, `fault_read`, and finds the record of
//!    that very address, `record_find`.
//! 5. `report_write`: it starts a time limit, `time_limit_start`, and flushes C's standard output.
//! 6. `report_end_write`: a function of its own writes the record's line and ends the process with status 101. The
//!    handler calls it once the flush is done, and the time limit does where the flush does not end.
//! 7. `previous_enter`: an illegal instruction without a record is none of nya's, and goes to the previous handler.
//!
//! At `-O1` and `-O2` a record is assembly in the trap's block, so LLVM inlines the function and each copy of the trap
//! brings its own record. At `-O0`, which inlines nothing, the records are data that names the blocks,
//! `Traps::records_write`, which takes LLVM a fraction of the work.
//!
//! The handler reads nothing of a module but its records, so it is the same for every program of a target: an object of
//! its own, which no edit of a source file generates again. Its symbols are hidden, and they are named by a hash of the
//! source it is written from, so of two nya libraries in one program those with one handler's source share it,
//! whichever copy the linker keeps, and those whose sources differ pass each other's traps on.

use std::fmt::Write as _;
use std::io::Write as _;

use nya_native::target::Architecture;
use nya_native::{
    Address, AtomicUpdate, BlockId, CCallee, CParameter, CParameterRole, CPrototype, Extension, FunctionId, GlobalId,
    IntegerOperation, ModuleWriter, NativeError, Optimization, Ordering, Predicate, TargetOptions, ValueId, ValueType,
};
use xxhash_rust::xxh3::Xxh3;

use crate::codegen_llvm::invalid;
use crate::ir::TrapSite;
use crate::ir::opcode::TrapKind;

/// The handler, the function that ends the process and the one that installs the handler. No nya function has a name of
/// theirs, all C's.
const HANDLER_SYMBOL_PREFIX: &str = "__nya_trap_report";
const END_SYMBOL_PREFIX: &str = "__nya_trap_end";
const INSTALL_SYMBOL_PREFIX: &str = "__nya_trap_install";
/// How many functions the handler is, the one that ends the process and the one that installs it included.
pub const HANDLER_FUNCTIONS: u32 = 3;
/// The object of the report where an output has several, a name no module or part of one has.
pub const REPORT_OBJECT: &str = "nya.trap_report";

/// The size of an address on each target `TrapReport::for_target` has a report for.
const POINTER_BYTES: u32 = Architecture::X86_64.pointer_bytes();

/// The one format of a trap's record, which starts and ends at a multiple of `RECORD_ALIGN` bytes: at `ADDRESS_PLACE`
/// the address of the trap's one instruction, at `LENGTH_PLACE` how many bytes the line to print has, a `u32`, and at
/// `LINE_PLACE` the line. A change of the format changes the names of `RecordSection` too, so that two nya libraries in
/// one program read their own records.
struct TrapRecord<'line> {
    line: &'line [u8],
}

const ADDRESS_PLACE: u32 = 0;
const LENGTH_PLACE: u32 = ADDRESS_PLACE + POINTER_BYTES;
const LINE_PLACE: u32 = LENGTH_PLACE + 4;
const RECORD_ALIGN: u32 = POINTER_BYTES;
/// How many records one global holds: LLVM replaces a global's value whole for each block it drops as unreachable.
const RECORDS_PER_GLOBAL: usize = 32;

impl TrapRecord<'_> {
    /// Appends the record to `bytes`, its address left zero.
    fn append(&self, bytes: &mut Vec<u8>) -> Result<(), NativeError> {
        let length = u32::try_from(self.line.len()).map_err(|_| invalid("a trap's line past 4 GiB"))?;
        bytes.extend_from_slice(&[0; LENGTH_PLACE as usize]);
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(self.line);
        bytes.resize(bytes.len().next_multiple_of(RECORD_ALIGN as usize), 0);
        Ok(())
    }

    /// Writes to `text`, in place of what it holds, the assembly of a trap, `instruction`, that writes its record into
    /// `section`. A numeric label may stand in one object any number of times, as each copy of the trap needs.
    fn assembly_write(&self, instruction: &str, section: RecordSection, text: &mut String) {
        text.clear();
        let _ = write!(text, "771:\n{instruction}\n.pushsection ");
        section.assembly_name_write(text);
        let _ = write!(text, "\n.balign {RECORD_ALIGN}\n.quad 771b\n.long {}\n.ascii \"", self.line.len());
        for byte in self.line {
            byte_escape(*byte, text);
        }
        let _ = write!(text, "\"\n.balign {RECORD_ALIGN}\n.popsection");
    }
}

/// Appends a byte of a line to the assembly in `text`: in octal, whatever the assembler or LLVM's templates could read
/// as more than a byte.
fn byte_escape(byte: u8, text: &mut String) {
    let is_plain = byte.is_ascii_alphanumeric() || b" :./_-".contains(&byte);
    if is_plain {
        text.push(char::from(byte));
        return;
    }
    text.push('\\');
    for shift in [6, 3, 0] {
        text.push(char::from(b'0' + (byte >> shift & 7)));
    }
}

/// The status a trap ends the process with, R-121.
const TRAP_STATUS: u128 = 101;
/// How often and how long each time the report waits for a standard error that is full and does not block: a second.
const TRAP_WAITS_MAX: u128 = 100;
const TRAP_WAIT_MILLISECONDS: u128 = 10;
/// How long the flush of standard output may take, whose lock another thread may hold and whose pipe may be full, and
/// then how long the line may, which is more than its waits.
const FLUSH_SECONDS: u128 = 1;
const LINE_SECONDS: u128 = 3;
/// `SIGPIPE`, `SIG_IGN`, `EINTR` and `EAGAIN` of Linux and Android, the same on every architecture of R-012.
const SIGNAL_PIPE: u128 = 13;
const SIGNAL_IGNORE: u128 = 1;
const ERROR_INTERRUPTED: u128 = 4;
const ERROR_WOULD_BLOCK: u128 = 11;
/// `SIGILL`, which an illegal instruction raises, and `SIG_DFL`, the same on every architecture of R-012 too.
const SIGNAL_ILLEGAL: u128 = 4;
const SIGNAL_DEFAULT: u128 = 0;
/// `SIGALRM`, by which the time limit's timer calls the function that ends the process.
const SIGNAL_ALARM: u128 = 14;
/// `CLOCK_MONOTONIC`, and of a `struct sigevent` the places of the signal, of `SIGEV_THREAD_ID`, which gives the signal
/// to one thread alone, and of that thread, and its size.
const CLOCK_MONOTONIC: u128 = 1;
const EVENT_SIGNAL_PLACE: u64 = 8;
const EVENT_NOTIFY_PLACE: u64 = 12;
const EVENT_THREAD_PLACE: u64 = 16;
const EVENT_NOTIFY_THREAD: u128 = 4;
const EVENT_BYTES: u64 = 64;
/// The place of the seconds until a timer passes in a `struct itimerspec`, the rest zero, so it passes once.
const TIMER_SECONDS_PLACE: usize = 16;
const TIMER_BYTES: usize = 32;
/// `SA_SIGINFO | SA_ONSTACK | SA_RESTART`: the handler takes the signal's `siginfo_t`, runs on the thread's alternate
/// stack where it has one, and lets a system call go on that a sent `SIGILL` interrupted.
const ACTION_FLAGS: u32 = 4 | 0x0800_0000 | 0x1000_0000;
/// `SA_NODEFER`: the signal may be handled again while its handler runs.
const ACTION_UNDEFERRED: u32 = 0x4000_0000;
/// `SA_RESETHAND`: the handler is entered once, and the signal has its default action from then on.
const ACTION_ONCE: u32 = 0x8000_0000;
/// `SIG_BLOCK` and `SIG_UNBLOCK`, and the size of the largest `sigset_t`, whose bits past the 64th no system reads.
const MASK_BLOCK: u128 = 0;
const MASK_UNBLOCK: u128 = 1;
const MASK_BYTES: usize = 128;
/// The places in a `siginfo_t` of its `si_code`, above zero where the processor raised the signal and not a process,
/// and of its `si_addr`, the address of the illegal instruction.
const SIGNAL_CODE_PLACE: u64 = 8;
const SIGNAL_ADDRESS_PLACE: u64 = 16;
/// `STATUS_ILLEGAL_INSTRUCTION`, and the places of the code and the instruction's address in an `EXCEPTION_RECORD`.
const EXCEPTION_ILLEGAL: u128 = 0xC000_001D;
const EXCEPTION_CODE_PLACE: u64 = 0;
const EXCEPTION_ADDRESS_PLACE: u64 = 16;
/// `EXCEPTION_CONTINUE_SEARCH`: the exception goes to the handlers after this one.
const EXCEPTION_PASSED_ON: u128 = 0;
/// A little endian `struct pollfd` over descriptor 2, its `events` being `POLLOUT`.
const POLL_STANDARD_ERROR_WRITABLE: u128 = 2 | 4 << 32;

/// Where an output's trap records lie, by its object format.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordSection {
    /// A section whose start and end the linker names. Each part of it goes with the code of its object, so
    /// `--gc-sections` drops the records of code it drops.
    Elf,
    /// The sections `<name>$<suffix>`, which the linker joins in the order of their suffixes.
    Coff,
}

impl RecordSection {
    fn name(self) -> &'static str {
        match self {
            Self::Elf => "nya_traps",
            Self::Coff => ".nyatr$m",
        }
    }

    /// Appends the section's name and flags to the assembly of a trap's block in `text`, a `$` written twice for LLVM.
    fn assembly_name_write(self, text: &mut String) {
        for character in self.name().chars() {
            if character == '$' {
                text.push('$');
            }
            text.push(character);
        }
        text.push_str(match self {
            Self::Elf => ",\"awo\",@progbits,.text",
            Self::Coff => ",\"dr\"",
        });
    }

    /// The first record's address and the one after the last record.
    fn bounds(self, writer: &mut ModuleWriter<'_>) -> Result<(Address, Address), NativeError> {
        match self {
            Self::Elf => {
                let mut bound = |side: &str| writer.global_declare_weak(&format!("__{side}_{}", self.name()), true);
                Ok((Address::Global(bound("start")), Address::Global(bound("stop"))))
            }
            Self::Coff => {
                // Each is a record of its own, of an empty line and the null address, which no trap has.
                let mut bound = |section: &str| {
                    let mut record = Vec::new();
                    TrapRecord { line: &[] }.append(&mut record)?;
                    let record = writer.constant_global(&record, &[], RECORD_ALIGN)?;
                    writer.global_section(record, section, None)?;
                    Ok::<_, NativeError>(Address::Global(record))
                };
                Ok((bound(".nyatr$a")?, bound(".nyatr$z")?))
            }
        }
    }
}

/// Whether the target's triple has, after its architecture, a component that starts with `name`: `none` names no
/// operating system, R-012, and `android` its C library.
fn target_names(target: &TargetOptions, name: &str) -> bool {
    target.triple.split('-').skip(1).any(|component| component.starts_with(name))
}

/// How the modules of one output report a trap.
pub struct TrapReport {
    handler_symbol: String,
    end_symbol: String,
    install_symbol: String,
    /// The illegal instruction a trap is.
    instruction: &'static str,
    /// Whether `llvm.trap` is that instruction, which takes LLVM less than assembly.
    is_llvm_trap: bool,
    system: System,
    section: RecordSection,
    optimization: Optimization,
}

impl TrapReport {
    /// `None` for a target whose code has no addresses, wasm64, or that has no C library: a trap is `llvm.trap` there.
    pub fn for_target(target: &TargetOptions, optimization: Optimization) -> Result<Option<Self>, NativeError> {
        // temporary(emitted_trap_handler): until P7
        if target_names(target, "none") {
            return Ok(None);
        }
        let (instruction, is_llvm_trap) = match target.architecture()? {
            Architecture::X86_64 => ("ud2", true),
            // `llvm.trap` is `brk` there, a breakpoint, which raises `SIGTRAP`.
            Architecture::Aarch64 => ("udf #0", false),
            Architecture::Riscv64 => ("unimp", true),
            Architecture::Riscv32 | Architecture::Wasm64 => return Ok(None),
        };
        let mut hasher = Xxh3::new();
        hasher.update(include_bytes!("trap_report.rs"));
        let hash = hasher.digest();
        Ok(Some(Self {
            handler_symbol: format!("{HANDLER_SYMBOL_PREFIX}.{hash:016x}"),
            end_symbol: format!("{END_SYMBOL_PREFIX}.{hash:016x}"),
            install_symbol: format!("{INSTALL_SYMBOL_PREFIX}.{hash:016x}"),
            instruction,
            is_llvm_trap,
            system: System::of(target),
            section: if target.is_windows() { RecordSection::Coff } else { RecordSection::Elf },
            optimization,
        }))
    }
}

/// Where a trap happens: its site in its file.
pub struct TrapPlace<'part> {
    pub path: &'part [u8],
    pub site: Option<&'part TrapSite>,
}

impl TrapPlace<'_> {
    /// Writes to `line`, in place of what it holds, what a trap of `kind` here prints.
    fn line_write(&self, kind: TrapKind, line: &mut Vec<u8>) {
        line.clear();
        let _ = write!(line, "trap: {}", kind.name());
        if let Some(site) = self.site {
            line.extend_from_slice(b" at ");
            line.extend_from_slice(self.path);
            let _ = write!(line, ":{}:{}", site.line, site.column);
        }
        line.push(b'\n');
    }
}

/// Writes the traps of one LLVM module, each one's line and, at `-O1` and `-O2`, its assembly in buffers kept for all of them.
pub struct Traps<'part> {
    architecture: Architecture,
    /// `None` where a trap reports nothing.
    report: Option<&'part TrapReport>,
    /// Whether the module has a trap that reports itself.
    are_reported: bool,
    /// The function whose section the records at `-O0` are kept with, the module's first: its functions share one.
    kept_with: Option<FunctionId>,
    /// The records at `-O0` that no global holds yet, and each one's place and block.
    records: Vec<u8>,
    record_addresses: Vec<(u32, Address)>,
    line: Vec<u8>,
    assembly: String,
}

impl<'part> Traps<'part> {
    pub fn new(architecture: Architecture, report: Option<&'part TrapReport>) -> Self {
        Self {
            architecture,
            report,
            are_reported: false,
            kept_with: None,
            records: Vec::new(),
            record_addresses: Vec::new(),
            line: Vec::new(),
            assembly: String::new(),
        }
    }

    /// Notes a function the module defines, for the linker to keep the module's records with it.
    pub fn records_keep_with(&mut self, function: FunctionId) {
        self.kept_with.get_or_insert(function);
    }

    /// Whether the module has a trap that reports itself.
    pub fn are_reported(&self) -> bool {
        self.are_reported
    }

    /// Traps for `kind` at `place` when `is_failed`, an `i1`, is true, or always without one, which ends the block
    /// being written; code after a conditional trap runs when it is false, and stands right behind the branch, so that
    /// a check that passes falls through. A condition that is the constant false, as of a constant divisor, writes
    /// nothing.
    pub fn trap_write(
        &mut self,
        writer: &mut ModuleWriter<'_>,
        is_failed: Option<ValueId>,
        kind: TrapKind,
        place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        if let Some(is_failed) = is_failed
            && writer.integer_constant_bits(is_failed)? == Some(0)
        {
            return Ok(());
        }
        let trap = writer.block_create()?;
        let proceed = match is_failed {
            Some(is_failed) => {
                let proceed = writer.block_create_next()?;
                writer.branch(is_failed, trap, proceed)?;
                Some(proceed)
            }
            None => {
                writer.jump(trap)?;
                None
            }
        };
        writer.block_begin(trap)?;
        match self.report {
            Some(report) => {
                self.are_reported = true;
                place.line_write(kind, &mut self.line);
                self.reported_trap_write(writer, report, trap)?;
            }
            // What `llvm.trap` is there, whose FastISel selects no intrinsic, R-294.
            None if self.architecture == Architecture::Wasm64 => {
                writer.assembly("unreachable")?;
                writer.unreachable()?;
            }
            None => writer.trap()?,
        }
        match proceed {
            Some(proceed) => writer.block_begin(proceed),
            None => Ok(()),
        }
    }

    /// Writes the instruction of the trap whose block, `trap`, is being written, and the record of the line it prints,
    /// `line`, which `-O0` only notes for `records_write`.
    fn reported_trap_write(
        &mut self,
        writer: &mut ModuleWriter<'_>,
        report: &TrapReport,
        trap: BlockId,
    ) -> Result<(), NativeError> {
        let record = TrapRecord { line: &self.line };
        if report.optimization != Optimization::None {
            record.assembly_write(report.instruction, report.section, &mut self.assembly);
            writer.assembly(&self.assembly)?;
            return writer.unreachable();
        }
        let address = Address::Block(writer.block_address(trap)?);
        self.record_addresses.push((self.records.len() as u32 + ADDRESS_PLACE, address));
        record.append(&mut self.records)?;
        if self.record_addresses.len() == RECORDS_PER_GLOBAL {
            self.records_write(writer)?;
        }
        if report.is_llvm_trap {
            return writer.trap();
        }
        writer.assembly(report.instruction)?;
        writer.unreachable()
    }

    /// Writes the records noted since the last call into a global of their own, none at `-O1` and `-O2`.
    pub fn records_write(&mut self, writer: &mut ModuleWriter<'_>) -> Result<(), NativeError> {
        let Some(report) = self.report else { return Ok(()) };
        if self.record_addresses.is_empty() {
            return Ok(());
        }
        let records = writer.constant_global(&self.records, &self.record_addresses, RECORD_ALIGN)?;
        self.records.clear();
        self.record_addresses.clear();
        writer.global_section(records, report.section.name(), self.kept_with)
    }
}

/// How a target's system gives the handler an illegal instruction, and what its C library calls the functions the
/// report needs.
#[derive(Clone, Copy)]
enum System {
    /// Linux and Android, by the signal `SIGILL`.
    Signals(SignalSystem),
    /// Windows, by a vectored exception handler, R-316. The handlers after it see each exception it passes on.
    Exceptions,
}

/// What differs between the systems with signals.
#[derive(Clone, Copy)]
struct SignalSystem {
    /// The function that returns `errno`'s address.
    errno_address: &'static str,
    /// The places of the handler, the mask and the flags in a `struct sigaction`, and its size.
    action_handler_place: u32,
    action_mask_place: u32,
    action_flags_place: u32,
    action_size: u32,
}

impl System {
    fn of(target: &TargetOptions) -> Self {
        if target.is_windows() {
            return Self::Exceptions;
        }
        // Bionic keeps the flags first and a mask of eight bytes, glibc and musl a mask of 128 bytes before the flags.
        Self::Signals(if target_names(target, "android") {
            SignalSystem {
                errno_address: "__errno",
                action_handler_place: 8,
                action_mask_place: 16,
                action_flags_place: 0,
                action_size: 32,
            }
        } else {
            SignalSystem {
                errno_address: "__errno_location",
                action_handler_place: 0,
                action_mask_place: 8,
                action_flags_place: 136,
                action_size: 152,
            }
        })
    }

    fn write_name(self) -> &'static str {
        match self {
            Self::Signals(_) => "write",
            Self::Exceptions => "_write",
        }
    }

    /// The bits of what C's `write` returns.
    fn write_bits(self) -> u32 {
        match self {
            Self::Signals(_) => 64,
            Self::Exceptions => 32,
        }
    }

    /// The bits of the one argument of `report_end_write`'s function, a signal's handler or a thread's start: the
    /// signal, or how many milliseconds the thread sleeps first.
    fn end_argument_bits(self) -> u32 {
        match self {
            Self::Signals(_) => 32,
            Self::Exceptions => 64,
        }
    }

    /// The section of addresses of functions the C library calls before `main`, as assembly gives it.
    fn start_section(self) -> &'static str {
        match self {
            Self::Signals(_) => ".init_array,\"aw\",@init_array",
            Self::Exceptions => ".CRT$$XCU,\"dr\"",
        }
    }
}

const WORD: ValueType = ValueType::Integer(32);
const LONG: ValueType = ValueType::Integer(64);

/// A call of the C function at `callee` with `arguments`, none of them narrower than its register's low half.
fn c_call_address(
    writer: &mut ModuleWriter<'_>,
    callee: ValueId,
    arguments: &[(ValueType, ValueId)],
    result: Option<ValueType>,
) -> Result<Option<ValueId>, NativeError> {
    let (types, values): (Vec<ValueType>, Vec<ValueId>) = arguments.iter().copied().unzip();
    let role = CParameterRole::Value(Extension::None);
    let prototype = CPrototype {
        parameters: types.into_iter().map(|value_type| CParameter { value_type, count: 0, role }).collect(),
        fixed: None,
        results: result.into_iter().collect(),
        result_extension: Extension::None,
    };
    let mut results = Vec::new();
    writer.call_c(CCallee { address: callee, prototype: &prototype }, &values, &mut results)?;
    Ok(results.pop())
}

/// A call of the C library's function `name`.
fn c_call(
    writer: &mut ModuleWriter<'_>,
    name: &str,
    arguments: &[(ValueType, ValueId)],
    result: Option<ValueType>,
) -> Result<Option<ValueId>, NativeError> {
    let function = writer.function_declare(name, &[], None)?;
    let callee = writer.address(Address::Function(function))?;
    c_call_address(writer, callee, arguments, result)
}

/// The value of type `value_type` at `place` bytes from `base`.
fn field_read(
    writer: &mut ModuleWriter<'_>,
    base: ValueId,
    place: u64,
    value_type: ValueType,
) -> Result<ValueId, NativeError> {
    let align = if value_type == WORD { 4 } else { POINTER_BYTES };
    let address = writer.offset_address(base, place)?;
    writer.load(value_type, address, align)
}

/// The bytes of a record's line, in 64 bits.
fn record_length_read(writer: &mut ModuleWriter<'_>, record: ValueId) -> Result<ValueId, NativeError> {
    let length = field_read(writer, record, u64::from(LENGTH_PLACE), WORD)?;
    writer.integer_resize_unsigned(length, 64)
}

/// What the handler keeps of the action that stood before its own: the `struct sigaction`, and after it a `u32`, one
/// once the handler is installed.
#[derive(Clone, Copy)]
struct PreviousAction {
    global: GlobalId,
    installed_place: u32,
}

/// What a report under way keeps: at `RECORD_PENDING_PLACE` the address of the record whose line nobody writes yet,
/// null where there is none, at `REPORT_STARTED_PLACE` a `u32`, one once a trap reports, and at `TIMER_PLACE` the
/// `timer_t` of its time limits.
#[derive(Clone, Copy)]
struct ReportState {
    global: GlobalId,
}

const RECORD_PENDING_PLACE: u64 = 0;
const REPORT_STARTED_PLACE: u64 = 8;
const TIMER_PLACE: u64 = 16;
const REPORT_STATE_BYTES: u64 = 24;

/// The functions that report a trap, both of C's calling convention.
#[derive(Clone, Copy)]
struct ReportFunctions {
    handler: FunctionId,
    end: FunctionId,
}

/// What the system tells the handler of an illegal instruction.
struct Fault {
    /// Whether the processor met an illegal instruction, at `address`: not so for a signal a process sent, nor for
    /// another exception.
    is_illegal: ValueId,
    address: ValueId,
}

impl TrapReport {
    /// Writes the handler, the function that installs it and the one that ends the process.
    pub fn write(&self, writer: &mut ModuleWriter<'_>) -> Result<(), NativeError> {
        let handler = match self.system {
            System::Signals(_) => {
                let parameters = [WORD, ValueType::Pointer, ValueType::Pointer];
                writer.function_declare(&self.handler_symbol, &parameters, None)?
            }
            System::Exceptions => writer.function_declare(&self.handler_symbol, &[ValueType::Pointer], Some(WORD))?,
        };
        writer.function_shared(handler)?;
        let end_result = match self.system {
            System::Signals(_) => None,
            System::Exceptions => Some(WORD),
        };
        let end = writer.function_declare(
            &self.end_symbol,
            &[ValueType::Integer(self.system.end_argument_bits())],
            end_result,
        )?;
        writer.function_shared(end)?;
        let functions = ReportFunctions { handler, end };
        let state = ReportState { global: writer.variable_global(REPORT_STATE_BYTES, POINTER_BYTES) };
        let previous = match self.system {
            System::Signals(system) => {
                let installed_place = system.action_size;
                let global = writer.variable_global(u64::from(installed_place) + 8, POINTER_BYTES);
                Some(PreviousAction { global, installed_place })
            }
            System::Exceptions => None,
        };
        self.install_write(writer, handler, previous)?;
        self.handler_write(writer, functions, state, previous)?;
        self.report_end_write(writer, end, state)
    }

    /// Writes the function that installs the handler, and its address among those the C library calls before `main`.
    /// Two objects may each name the one copy the linker keeps of it, so the second call does nothing: it would take
    /// the handler for its own previous one.
    fn install_write(
        &self,
        writer: &mut ModuleWriter<'_>,
        handler: FunctionId,
        previous: Option<PreviousAction>,
    ) -> Result<(), NativeError> {
        let install = writer.function_declare(&self.install_symbol, &[], None)?;
        writer.function_shared(install)?;
        writer.function_body_begin(install)?;
        writer.assembly(&format!(
            ".pushsection {}\n.balign {POINTER_BYTES}\n.quad {}\n.popsection",
            self.system.start_section(),
            self.install_symbol
        ))?;
        match (self.system, previous) {
            (System::Signals(system), Some(previous)) => handler_install(writer, system, handler, previous)?,
            _ => {
                let is_first = writer.integer_constant(32, 0)?;
                let handler = writer.address(Address::Function(handler))?;
                let arguments = [(WORD, is_first), (ValueType::Pointer, handler)];
                c_call(writer, "AddVectoredExceptionHandler", &arguments, Some(ValueType::Pointer))?;
            }
        }
        writer.return_value(None)
    }

    /// Writes the default handler: it reports a trap, which ends the process, and any other illegal instruction it
    /// passes on.
    fn handler_write(
        &self,
        writer: &mut ModuleWriter<'_>,
        functions: ReportFunctions,
        state: ReportState,
        previous: Option<PreviousAction>,
    ) -> Result<(), NativeError> {
        writer.function_body_begin(functions.handler)?;
        let (search, foreign) = (writer.block_create()?, writer.block_create()?);
        let fault = self.fault_read(writer)?;
        writer.branch(fault.is_illegal, search, foreign)?;

        writer.block_begin(search)?;
        let record = self.record_find(writer, fault.address, foreign)?;
        self.report_write(writer, functions.end, state, record)?;

        writer.block_begin(foreign)?;
        match previous {
            Some(previous) => previous_enter(writer, self.system, previous, fault.is_illegal),
            None => {
                let passed_on = writer.integer_constant(32, EXCEPTION_PASSED_ON)?;
                writer.return_value(Some(passed_on))
            }
        }
    }

    /// Reads the handler's arguments: `(signal, siginfo_t *, context)`, or `EXCEPTION_POINTERS *`, whose first field
    /// leads to the `EXCEPTION_RECORD`.
    fn fault_read(&self, writer: &mut ModuleWriter<'_>) -> Result<Fault, NativeError> {
        match self.system {
            System::Signals(_) => {
                let information = writer.parameter(1)?;
                let code = field_read(writer, information, SIGNAL_CODE_PLACE, WORD)?;
                let address = field_read(writer, information, SIGNAL_ADDRESS_PLACE, ValueType::Pointer)?;
                let zero = writer.integer_constant(32, 0)?;
                let is_illegal = writer.compare(Predicate::GreaterSigned, code, zero)?;
                Ok(Fault { is_illegal, address })
            }
            System::Exceptions => {
                let pointers = writer.parameter(0)?;
                let exception = field_read(writer, pointers, 0, ValueType::Pointer)?;
                let code = field_read(writer, exception, EXCEPTION_CODE_PLACE, WORD)?;
                let address = field_read(writer, exception, EXCEPTION_ADDRESS_PLACE, ValueType::Pointer)?;
                let illegal = writer.integer_constant(32, EXCEPTION_ILLEGAL)?;
                let is_illegal = writer.compare(Predicate::Equal, code, illegal)?;
                Ok(Fault { is_illegal, address })
            }
        }
    }

    /// Finds the record of the trap at `address`. Code after it runs with the record, and without one `missing` does.
    fn record_find(
        &self,
        writer: &mut ModuleWriter<'_>,
        address: ValueId,
        missing: BlockId,
    ) -> Result<ValueId, NativeError> {
        let (first_record, records_end) = self.section.bounds(writer)?;
        let first_record = writer.address(first_record)?;
        let records_end = writer.address(records_end)?;
        let (search, read, next, found) =
            (writer.block_create()?, writer.block_create()?, writer.block_create()?, writer.block_create()?);
        let (record_pass, record) = writer.block_argument(search, ValueType::Pointer)?;
        writer.argument_pass(record_pass, first_record)?;
        writer.jump(search)?;

        writer.block_begin(search)?;
        let is_past_last = writer.compare(Predicate::Equal, record, records_end)?;
        writer.branch(is_past_last, missing, read)?;

        writer.block_begin(read)?;
        let record_address = field_read(writer, record, u64::from(ADDRESS_PLACE), ValueType::Pointer)?;
        let is_found = writer.compare(Predicate::Equal, record_address, address)?;
        writer.branch(is_found, found, next)?;

        writer.block_begin(next)?;
        let length = record_length_read(writer, record)?;
        let padding_most = writer.integer_constant(64, u128::from(LINE_PLACE + RECORD_ALIGN - 1))?;
        let past_record = writer.integer_binary(IntegerOperation::Add, length, padding_most)?;
        let align_mask = writer.integer_constant(64, u128::from(!u64::from(RECORD_ALIGN - 1)))?;
        let record_size = writer.integer_binary(IntegerOperation::And, past_record, align_mask)?;
        let next_record = writer.element_address(record, record_size, 1)?;
        writer.argument_pass(record_pass, next_record)?;
        writer.jump(search)?;

        writer.block_begin(found)?;
        Ok(record)
    }

    /// Reports the trap of `record`: what C's standard output holds is written first, as far as the time limit lets it,
    /// and then `end` writes the line and ends the process. A trap on another thread meanwhile only waits for that end.
    fn report_write(
        &self,
        writer: &mut ModuleWriter<'_>,
        end: FunctionId,
        state: ReportState,
        record: ValueId,
    ) -> Result<(), NativeError> {
        let (report, wait) = (writer.block_create()?, writer.block_create()?);
        let state = writer.address(Address::Global(state.global))?;
        let started_place = writer.offset_address(state, REPORT_STARTED_PLACE)?;
        let one = writer.integer_constant(32, 1)?;
        let started = writer.atomic_update(AtomicUpdate::Exchange, started_place, one, Ordering::Sequential)?;
        let zero = writer.integer_constant(32, 0)?;
        let is_first = writer.compare(Predicate::Equal, started, zero)?;
        writer.branch(is_first, report, wait)?;

        writer.block_begin(wait)?;
        self.sleep(writer)?;
        writer.jump(wait)?;

        writer.block_begin(report)?;
        // Ahead of the time limit, whichever `SIGALRM` calls `end` first.
        let pending_place = writer.offset_address(state, RECORD_PENDING_PLACE)?;
        writer.atomic_store(record, pending_place, Ordering::Sequential)?;
        if let System::Signals(system) = self.system {
            // An output whose reader is gone fails its write from here on, where `SIGPIPE` would end the process.
            signal_set(writer, SIGNAL_PIPE, SIGNAL_IGNORE)?;
            timer_create(writer, state)?;
            alarm_take(writer, system, end)?;
        }
        self.time_limit_start(writer, end, state, FLUSH_SECONDS)?;
        let standard_output = self.standard_output_read(writer)?;
        c_call(writer, "fflush", &[(ValueType::Pointer, standard_output)], Some(WORD))?;
        let argument = writer.integer_constant(self.system.end_argument_bits(), 0)?;
        writer.call(end, &[argument])?;
        writer.unreachable()
    }

    /// Writes the function that ends the process with status 101, without running anything registered for its exit, and
    /// before that the line of the pending record. It takes the record, so of the handler and a time limit that both
    /// call it one writes the line. The one that finds none is the limit of that writing, or a limit that passed just
    /// as the flush ended, and so gives the writer a moment more.
    fn report_end_write(
        &self,
        writer: &mut ModuleWriter<'_>,
        end: FunctionId,
        state: ReportState,
    ) -> Result<(), NativeError> {
        writer.function_body_begin(end)?;
        if let System::Exceptions = self.system {
            let milliseconds = writer.parameter(0)?;
            let milliseconds = writer.integer_resize_unsigned(milliseconds, 32)?;
            c_call(writer, "Sleep", &[(WORD, milliseconds)], None)?;
        }
        let state = writer.address(Address::Global(state.global))?;
        // Before the record is taken: a limit that passes between the two then finds it.
        self.time_limit_start(writer, end, state, LINE_SECONDS)?;
        let pending_place = writer.offset_address(state, RECORD_PENDING_PLACE)?;
        let none = writer.pointer_null()?;
        let record = writer.atomic_update(AtomicUpdate::Exchange, pending_place, none, Ordering::Sequential)?;
        let is_pending = writer.compare(Predicate::NotEqual, record, none)?;
        let (line, taken, exit) = (writer.block_create()?, writer.block_create()?, writer.block_create()?);
        writer.branch(is_pending, line, taken)?;

        writer.block_begin(line)?;
        self.line_write(writer, record)?;
        writer.jump(exit)?;

        writer.block_begin(taken)?;
        self.sleep(writer)?;
        writer.jump(exit)?;

        writer.block_begin(exit)?;
        let status = writer.integer_constant(32, TRAP_STATUS)?;
        c_call(writer, "_exit", &[(WORD, status)], None)?;
        writer.unreachable()
    }

    /// Has the system call `end` in `seconds`, whatever the threads of the process wait for then: by the timer of the
    /// report's `state`, whose second limit replaces the first, or on a thread of its own.
    fn time_limit_start(
        &self,
        writer: &mut ModuleWriter<'_>,
        end: FunctionId,
        state: ValueId,
        seconds: u128,
    ) -> Result<(), NativeError> {
        match self.system {
            System::Signals(_) => {
                let timer = field_read(writer, state, TIMER_PLACE, LONG)?;
                let mut limit = vec![0; TIMER_BYTES];
                limit[TIMER_SECONDS_PLACE..TIMER_SECONDS_PLACE + 8].copy_from_slice(&(seconds as u64).to_le_bytes());
                let limit = writer.constant_global(&limit, &[], POINTER_BYTES)?;
                let limit = writer.address(Address::Global(limit))?;
                let from_now = writer.integer_constant(32, 0)?;
                let previous_limit = writer.pointer_null()?;
                let arguments = [
                    (LONG, timer),
                    (WORD, from_now),
                    (ValueType::Pointer, limit),
                    (ValueType::Pointer, previous_limit),
                ];
                c_call(writer, "timer_settime", &arguments, Some(WORD))?;
            }
            System::Exceptions => {
                let null = writer.pointer_null()?;
                let stack_size = writer.integer_constant(64, 0)?;
                let start = writer.address(Address::Function(end))?;
                let milliseconds = writer.integer_constant(64, seconds * 1000)?;
                let flags = writer.integer_constant(32, 0)?;
                let arguments = [
                    (ValueType::Pointer, null),
                    (LONG, stack_size),
                    (ValueType::Pointer, start),
                    (LONG, milliseconds),
                    (WORD, flags),
                    (ValueType::Pointer, null),
                ];
                c_call(writer, "CreateThread", &arguments, Some(ValueType::Pointer))?;
            }
        }
        Ok(())
    }

    /// The thread sleeps for `TRAP_WAIT_MILLISECONDS`.
    fn sleep(&self, writer: &mut ModuleWriter<'_>) -> Result<(), NativeError> {
        let milliseconds = writer.integer_constant(32, TRAP_WAIT_MILLISECONDS)?;
        match self.system {
            System::Signals(_) => {
                let descriptors = writer.pointer_null()?;
                let count = writer.integer_constant(64, 0)?;
                let arguments = [(ValueType::Pointer, descriptors), (LONG, count), (WORD, milliseconds)];
                c_call(writer, "poll", &arguments, Some(WORD))?;
            }
            System::Exceptions => {
                c_call(writer, "Sleep", &[(WORD, milliseconds)], None)?;
            }
        }
        Ok(())
    }

    /// C's `stdout`.
    fn standard_output_read(&self, writer: &mut ModuleWriter<'_>) -> Result<ValueId, NativeError> {
        match self.system {
            System::Signals(_) => {
                let variable = writer.global_declare_weak("stdout", false);
                let place = writer.address(Address::Global(variable))?;
                writer.load(ValueType::Pointer, place, POINTER_BYTES)
            }
            System::Exceptions => {
                let descriptor = writer.integer_constant(32, 1)?;
                c_call(writer, "__acrt_iob_func", &[(WORD, descriptor)], Some(ValueType::Pointer))?
                    .ok_or_else(|| invalid("a stream without an address"))
            }
        }
    }

    /// Writes the line of `record` to standard error. A write may take a part of the line. One a signal interrupted is
    /// made again, and one a full nonblocking descriptor refused after each of at most `TRAP_WAITS_MAX` waits; any
    /// other failure leaves nowhere to say so, and the status still tells.
    fn line_write(&self, writer: &mut ModuleWriter<'_>, record: ValueId) -> Result<(), NativeError> {
        let line = writer.offset_address(record, u64::from(LINE_PLACE))?;
        let length = record_length_read(writer, record)?;
        let (output, rest, end) = (writer.block_create()?, writer.block_create()?, writer.block_create()?);
        let (text_pass, text) = writer.block_argument(output, ValueType::Pointer)?;
        let (remaining_pass, remaining) = writer.block_argument(output, LONG)?;
        // How often a full standard error is still waited for.
        let (waits_pass, waits) = writer.block_argument(output, WORD)?;
        let waits_most = writer.integer_constant(32, TRAP_WAITS_MAX)?;
        writer.argument_pass(text_pass, line)?;
        writer.argument_pass(remaining_pass, length)?;
        writer.argument_pass(waits_pass, waits_most)?;
        writer.jump(output)?;

        writer.block_begin(output)?;
        let zero = writer.integer_constant(64, 0)?;
        let standard_error = writer.integer_constant(32, 2)?;
        let arguments = [(WORD, standard_error), (ValueType::Pointer, text), (LONG, remaining)];
        let result = ValueType::Integer(self.system.write_bits());
        let written = c_call(writer, self.system.write_name(), &arguments, Some(result))?
            .ok_or_else(|| invalid("a write without a result"))?;
        let written = writer.integer_resize(written, 64, true)?;
        let is_written = writer.compare(Predicate::GreaterSigned, written, zero)?;
        match self.system {
            System::Exceptions => writer.branch(is_written, rest, end)?,
            System::Signals(system) => {
                let (failed, refused, wait) = (writer.block_create()?, writer.block_create()?, writer.block_create()?);
                let again = [(text_pass, text), (remaining_pass, remaining)];
                writer.branch(is_written, rest, failed)?;

                writer.block_begin(failed)?;
                let error_place = c_call(writer, system.errno_address, &[], Some(ValueType::Pointer))?
                    .ok_or_else(|| invalid("an errno without an address"))?;
                let error = writer.load(WORD, error_place, 4)?;
                let interrupted = writer.integer_constant(32, ERROR_INTERRUPTED)?;
                let is_interrupted = writer.compare(Predicate::Equal, error, interrupted)?;
                for (argument, value) in again.into_iter().chain([(waits_pass, waits)]) {
                    writer.argument_pass(argument, value)?;
                }
                writer.branch(is_interrupted, output, refused)?;

                writer.block_begin(refused)?;
                let would_block = writer.integer_constant(32, ERROR_WOULD_BLOCK)?;
                let is_full = writer.compare(Predicate::Equal, error, would_block)?;
                let none = writer.integer_constant(32, 0)?;
                let may_wait = writer.compare(Predicate::NotEqual, waits, none)?;
                let waits_again = writer.integer_binary(IntegerOperation::And, is_full, may_wait)?;
                writer.branch(waits_again, wait, end)?;

                writer.block_begin(wait)?;
                let request = writer.stack_slot(8, 8)?;
                let writable = writer.integer_constant(64, POLL_STANDARD_ERROR_WRITABLE)?;
                writer.store(writable, request, 8)?;
                let count = writer.integer_constant(64, 1)?;
                let milliseconds = writer.integer_constant(32, TRAP_WAIT_MILLISECONDS)?;
                let arguments = [(ValueType::Pointer, request), (LONG, count), (WORD, milliseconds)];
                c_call(writer, "poll", &arguments, Some(WORD))?;
                let one = writer.integer_constant(32, 1)?;
                let waits_left = writer.integer_binary(IntegerOperation::Subtract, waits, one)?;
                for (argument, value) in again.into_iter().chain([(waits_pass, waits_left)]) {
                    writer.argument_pass(argument, value)?;
                }
                writer.jump(output)?;
            }
        }

        writer.block_begin(rest)?;
        let rest_text = writer.element_address(text, written, 1)?;
        let rest_length = writer.integer_binary(IntegerOperation::Subtract, remaining, written)?;
        let is_unwritten = writer.compare(Predicate::NotEqual, rest_length, zero)?;
        writer.argument_pass(text_pass, rest_text)?;
        writer.argument_pass(remaining_pass, rest_length)?;
        writer.argument_pass(waits_pass, waits)?;
        writer.branch(is_unwritten, output, end)?;
        writer.block_begin(end)
    }
}

/// Installs `handler` for `SIGILL` once, and keeps the action that stood there in `previous`.
fn handler_install(
    writer: &mut ModuleWriter<'_>,
    system: SignalSystem,
    handler: FunctionId,
    previous: PreviousAction,
) -> Result<(), NativeError> {
    let (first, end) = (writer.block_create()?, writer.block_create()?);
    let previous_action = writer.address(Address::Global(previous.global))?;
    let installed_address = writer.offset_address(previous_action, u64::from(previous.installed_place))?;
    let installed = writer.load(WORD, installed_address, 4)?;
    let zero = writer.integer_constant(32, 0)?;
    let is_first = writer.compare(Predicate::Equal, installed, zero)?;
    writer.branch(is_first, first, end)?;

    writer.block_begin(first)?;
    let one = writer.integer_constant(32, 1)?;
    writer.store(one, installed_address, 4)?;
    signal_action_set(writer, system, SIGNAL_ILLEGAL, handler, ACTION_FLAGS, Some(previous_action))?;
    writer.jump(end)?;
    writer.block_begin(end)
}

/// Calls C's `sigaction` to have `signal` call `handler`, and keeps the action that stood there at `previous_action`.
fn signal_action_set(
    writer: &mut ModuleWriter<'_>,
    system: SignalSystem,
    signal: u128,
    handler: FunctionId,
    flags: u32,
    previous_action: Option<ValueId>,
) -> Result<(), NativeError> {
    let mut action = vec![0; system.action_size as usize];
    let flags_place = system.action_flags_place as usize;
    action[flags_place..flags_place + 4].copy_from_slice(&flags.to_le_bytes());
    let handler_address = (system.action_handler_place, Address::Function(handler));
    let action = writer.constant_global(&action, &[handler_address], POINTER_BYTES)?;
    let action = writer.address(Address::Global(action))?;
    let signal = writer.integer_constant(32, signal)?;
    let previous_action = match previous_action {
        Some(previous_action) => previous_action,
        None => writer.pointer_null()?,
    };
    let arguments = [(WORD, signal), (ValueType::Pointer, action), (ValueType::Pointer, previous_action)];
    c_call(writer, "sigaction", &arguments, Some(WORD))?;
    Ok(())
}

/// Makes the timer of the report's `state`, which gives `SIGALRM` to this thread. No other thread can take that away,
/// as one in `sigwait` may a signal given to the process, `alarm`'s among them.
fn timer_create(writer: &mut ModuleWriter<'_>, state: ValueId) -> Result<(), NativeError> {
    let event = writer.stack_slot(EVENT_BYTES, POINTER_BYTES)?;
    let signal = writer.integer_constant(32, SIGNAL_ALARM)?;
    let notify = writer.integer_constant(32, EVENT_NOTIFY_THREAD)?;
    let thread = c_call(writer, "gettid", &[], Some(WORD))?.ok_or_else(|| invalid("a thread without a number"))?;
    for (place, value) in [(EVENT_SIGNAL_PLACE, signal), (EVENT_NOTIFY_PLACE, notify), (EVENT_THREAD_PLACE, thread)] {
        let address = writer.offset_address(event, place)?;
        writer.store(value, address, 4)?;
    }
    let clock = writer.integer_constant(32, CLOCK_MONOTONIC)?;
    let timer = writer.offset_address(state, TIMER_PLACE)?;
    let arguments = [(WORD, clock), (ValueType::Pointer, event), (ValueType::Pointer, timer)];
    c_call(writer, "timer_create", &arguments, Some(WORD))?;
    Ok(())
}

/// Has `SIGALRM` call `end` whatever the program did with that signal: its timer of `setitimer` or `alarm` stops, a
/// signal that waits is dropped, as `SIG_IGN` does, its handler is replaced and the thread takes the signal.
fn alarm_take(writer: &mut ModuleWriter<'_>, system: SignalSystem, end: FunctionId) -> Result<(), NativeError> {
    let stop = writer.integer_constant(32, 0)?;
    c_call(writer, "alarm", &[(WORD, stop)], Some(WORD))?;
    signal_set(writer, SIGNAL_ALARM, SIGNAL_IGNORE)?;
    // Undeferred, so that the limit of the line's writing passes also where that of the flush brought it about.
    signal_action_set(writer, system, SIGNAL_ALARM, end, ACTION_FLAGS | ACTION_UNDEFERRED, None)?;
    signal_mask_change(writer, MASK_UNBLOCK, SIGNAL_ALARM)
}

/// Changes by `change`, `MASK_BLOCK` or `MASK_UNBLOCK`, whether the thread takes `signal`.
fn signal_mask_change(writer: &mut ModuleWriter<'_>, change: u128, signal: u128) -> Result<(), NativeError> {
    let mut signals = vec![0; MASK_BYTES];
    signals[..8].copy_from_slice(&(1u64 << (signal - 1)).to_le_bytes());
    let signals = writer.constant_global(&signals, &[], POINTER_BYTES)?;
    let signals = writer.address(Address::Global(signals))?;
    thread_mask_change(writer, change, signals)
}

/// Changes by `change` whether the thread takes the signals of the `sigset_t` at `signals`.
fn thread_mask_change(writer: &mut ModuleWriter<'_>, change: u128, signals: ValueId) -> Result<(), NativeError> {
    let change = writer.integer_constant(32, change)?;
    let previous_mask = writer.pointer_null()?;
    let arguments = [(WORD, change), (ValueType::Pointer, signals), (ValueType::Pointer, previous_mask)];
    c_call(writer, "sigprocmask", &arguments, Some(WORD))?;
    Ok(())
}

/// Writes what `write` does into a block that runs only where `flags` hold `flag`, and goes on after it.
fn flagged_write(
    writer: &mut ModuleWriter<'_>,
    flags: ValueId,
    flag: u32,
    write: impl FnOnce(&mut ModuleWriter<'_>) -> Result<(), NativeError>,
) -> Result<(), NativeError> {
    let (flagged, proceed) = (writer.block_create()?, writer.block_create()?);
    let bit = writer.integer_constant(32, u128::from(flag))?;
    let held = writer.integer_binary(IntegerOperation::And, flags, bit)?;
    let zero = writer.integer_constant(32, 0)?;
    let is_held = writer.compare(Predicate::NotEqual, held, zero)?;
    writer.branch(is_held, flagged, proceed)?;
    writer.block_begin(flagged)?;
    write(writer)?;
    writer.jump(proceed)?;
    writer.block_begin(proceed)
}

/// Does before a call of the previous handler what the system does before it calls one: the action is the default from
/// now on where the handler is to be entered once, and the thread takes the signals its flags and mask say, until nya's
/// handler returns and the system puts the thread's own mask back. nya's handler stays installed whatever they say.
fn previous_action_apply(
    writer: &mut ModuleWriter<'_>,
    system: SignalSystem,
    action: ValueId,
    handler_place: ValueId,
) -> Result<(), NativeError> {
    let flags = field_read(writer, action, u64::from(system.action_flags_place), WORD)?;
    flagged_write(writer, flags, ACTION_ONCE, |writer| {
        let default = writer.integer_constant(64, SIGNAL_DEFAULT)?;
        writer.atomic_store(default, handler_place, Ordering::Sequential)
    })?;
    flagged_write(writer, flags, ACTION_UNDEFERRED, |writer| signal_mask_change(writer, MASK_UNBLOCK, SIGNAL_ILLEGAL))?;
    let signals = writer.offset_address(action, u64::from(system.action_mask_place))?;
    thread_mask_change(writer, MASK_BLOCK, signals)
}

/// Gives the signal the handler took to the previous handler, which may return, or does what the system would have
/// done: it ends the process by `SIGILL`, unless the signal is ignored and a process sent it, `is_illegal` being false.
/// An illegal instruction ends the process also where the signal is ignored.
fn previous_enter(
    writer: &mut ModuleWriter<'_>,
    system: System,
    previous: PreviousAction,
    is_illegal: ValueId,
) -> Result<(), NativeError> {
    let System::Signals(system) = system else { return Err(invalid("a previous handler without signals")) };
    let (enter, without, default, end) =
        (writer.block_create()?, writer.block_create()?, writer.block_create()?, writer.block_create()?);
    let action = writer.address(Address::Global(previous.global))?;
    let handler_place = writer.offset_address(action, u64::from(system.action_handler_place))?;
    let handler_bits = writer.load(LONG, handler_place, 8)?;
    let ignore = writer.integer_constant(64, SIGNAL_IGNORE)?;
    let is_function = writer.compare(Predicate::GreaterUnsigned, handler_bits, ignore)?;
    writer.branch(is_function, enter, without)?;

    // One without `SA_SIGINFO` takes the signal alone, and on every architecture here finds it where this one does.
    writer.block_begin(enter)?;
    let handler = writer.load(ValueType::Pointer, handler_place, POINTER_BYTES)?;
    previous_action_apply(writer, system, action, handler_place)?;
    let arguments = [
        (WORD, writer.parameter(0)?),
        (ValueType::Pointer, writer.parameter(1)?),
        (ValueType::Pointer, writer.parameter(2)?),
    ];
    c_call_address(writer, handler, &arguments, None)?;
    writer.jump(end)?;

    writer.block_begin(without)?;
    let is_default = writer.compare(Predicate::NotEqual, handler_bits, ignore)?;
    let ends_process = writer.integer_binary(IntegerOperation::Or, is_default, is_illegal)?;
    writer.branch(ends_process, default, end)?;

    // The signal waits until the handler returns, and ends the process at the instruction it was met at.
    writer.block_begin(default)?;
    signal_set(writer, SIGNAL_ILLEGAL, SIGNAL_DEFAULT)?;
    let illegal = writer.integer_constant(32, SIGNAL_ILLEGAL)?;
    c_call(writer, "raise", &[(WORD, illegal)], Some(WORD))?;
    writer.jump(end)?;

    writer.block_begin(end)?;
    writer.return_value(None)
}

/// Calls C's `signal` to give `signal` the action `action`, `SIG_DFL` or `SIG_IGN`.
fn signal_set(writer: &mut ModuleWriter<'_>, signal: u128, action: u128) -> Result<(), NativeError> {
    let signal = writer.integer_constant(32, signal)?;
    let action = writer.integer_constant(64, action)?;
    c_call(writer, "signal", &[(WORD, signal), (LONG, action)], Some(ValueType::Pointer))?;
    Ok(())
}
