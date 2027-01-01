//! The targets of R-012, one row each, COMPILER_SPEC, Backends, linking and targets: what every part of the compiler
//! knows of the machine a program is built for. The checker, the interpreter, the lowering, the code generator, the
//! linker and `nya bind` read the same row. A fact of the processor alone stands at its `Architecture`, which a triple
//! names too, and nothing outside this file writes the size of a pointer as a number.

/// The largest pointer of any target, for what holds one of each.
pub const POINTER_BYTES_MAX: u32 = 8;

/// The processors of R-012's targets. `Riscv32` is RV32IMC, which every ESP32 with a RISC-V core runs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Architecture {
    X86_64,
    Aarch64,
    Riscv64,
    Riscv32,
    Wasm64,
}

impl Architecture {
    /// The architecture a triple's first component names, `None` for one R-012 has no target of.
    pub fn of_triple(triple: &str) -> Option<Self> {
        match triple.split('-').next().unwrap_or_default() {
            "x86_64" => Some(Self::X86_64),
            "aarch64" | "arm64" => Some(Self::Aarch64),
            "riscv64" => Some(Self::Riscv64),
            "riscv32" => Some(Self::Riscv32),
            "wasm64" => Some(Self::Wasm64),
            _ => None,
        }
    }

    /// The size and alignment of a pointer.
    pub const fn pointer_bytes(self) -> u32 {
        match self {
            Self::X86_64 | Self::Aarch64 | Self::Riscv64 | Self::Wasm64 => 8,
            Self::Riscv32 => 4,
        }
    }

    /// The features beside those of LLVM's `generic` CPU, which is RV64I and soft-float on riscv64, and has no tail
    /// calls on wasm64, which `musttail` needs, R-390. riscv32 has loads and stores of 32 bits that are atomic by
    /// themselves and no instruction for any other atomic operation.
    pub const fn features(self) -> &'static str {
        match self {
            Self::Riscv64 => "+m,+a,+f,+d,+c",
            Self::Riscv32 => "+m,+c,+forced-atomics",
            Self::Wasm64 => "+tail-call",
            Self::X86_64 | Self::Aarch64 => "",
        }
    }

    /// The ABI set on LLVM's TargetMachine, as the module flag `target-abi` and in clang, where the triple's default is
    /// not it.
    pub const fn abi(self) -> Option<&'static str> {
        match self {
            Self::Riscv64 => Some("lp64d"),
            Self::Riscv32 => Some("ilp32"),
            Self::X86_64 | Self::Aarch64 | Self::Wasm64 => None,
        }
    }

    /// The bits of the widest atomic the features above do without a lock, past which LLVM calls a library's.
    pub const fn atomic_bits_max(self) -> u32 {
        match self {
            Self::Aarch64 => 128,
            Self::X86_64 | Self::Riscv64 | Self::Wasm64 => 64,
            Self::Riscv32 => 32,
        }
    }

    /// Whether the features above hold a fused multiply-add of `f32` and `f64`; LLVM calls libm's `fma` elsewhere,
    /// which R-042 keeps out.
    pub const fn fused_multiply_add(self) -> bool {
        matches!(self, Self::Aarch64 | Self::Riscv64)
    }

    /// Position-independent code, but on wasm64, where the mode is dynamic linking's: it reaches each address through a
    /// table of imported globals, which FastISel hands on, R-294; and on riscv32, whose image stands at fixed addresses.
    pub const fn position_independent(self) -> bool {
        !matches!(self, Self::Wasm64 | Self::Riscv32)
    }

    /// FastISel where LLVM has it; RISC-V has none and takes SelectionDAG, R-294.
    pub const fn fast_isel(self) -> bool {
        !matches!(self, Self::Riscv64 | Self::Riscv32)
    }
}

/// What a program runs on, the second half of a target's name; `None` is no operating system, R-180.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    Linux,
    Android,
    Windows,
    Web,
    None,
}

/// The container of a target's objects and executables.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ObjectFormat {
    Elf,
    Coff,
    Wasm,
}

/// The command line lld reads for a target, R-011: its ELF, MinGW or WebAssembly driver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkerFlavor {
    Gnu,
    MinGw,
    Wasm,
}

/// One target of R-012, by the pair `-target` names and the triple LLVM and clang take. Beside what its processor says:
///
/// - `align_of_8_bytes` is the alignment of an integer or a float of 8 bytes, which some C ABIs put below its size,
///   R-330.
/// - `checked_from` is the phase that first checks a program for it and `built_from` the one that first generates its
///   code, `None` for what stands already.
/// - `archives_directory` is that of its shipped C archives under the toolchain's `archives/`, R-403.
/// - `system_library` stands before and after a system library's name on the linker's command line.
/// - `section_collection` are the linker's flags that drop each section no kept one reaches, R-403, and
///   `library_collection` those that keep a system library no kept section names out of the executable's own list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    pub name: &'static str,
    pub triple: &'static str,
    pub architecture: Architecture,
    pub system: System,
    pub align_of_8_bytes: u32,
    pub checked_from: Option<&'static str>,
    pub built_from: Option<&'static str>,
    pub object_format: ObjectFormat,
    pub linker_flavor: LinkerFlavor,
    pub archives_directory: &'static str,
    pub system_library: [&'static str; 2],
    pub section_collection: &'static [&'static str],
    pub library_collection: &'static [&'static str],
}

const fn linux(name: &'static str, architecture: Architecture, triple: &'static str) -> Target {
    Target {
        name,
        triple,
        architecture,
        system: System::Linux,
        align_of_8_bytes: 8,
        checked_from: None,
        built_from: None,
        object_format: ObjectFormat::Elf,
        linker_flavor: LinkerFlavor::Gnu,
        archives_directory: name,
        system_library: ["-l", ""],
        section_collection: &["--gc-sections"],
        library_collection: &["--as-needed"],
    }
}

const fn none(name: &'static str, architecture: Architecture, triple: &'static str) -> Target {
    Target {
        system: System::None,
        checked_from: Some("P5"),
        built_from: Some("P5"),
        ..linux(name, architecture, triple)
    }
}

const fn android(name: &'static str, architecture: Architecture, triple: &'static str) -> Target {
    Target { system: System::Android, ..linux(name, architecture, triple) }
}

const fn windows(name: &'static str, architecture: Architecture, triple: &'static str) -> Target {
    Target {
        system: System::Windows,
        object_format: ObjectFormat::Coff,
        linker_flavor: LinkerFlavor::MinGw,
        ..linux(name, architecture, triple)
    }
}

/// Every target, in the order of R-012, which decides between two bindings of `nya bind` that equally many share. Linux
/// is glibc's triple while the system `cc` links the host, P8, and Windows mingw-w64's, whose headers `nya` ships,
/// R-013.
pub const TARGETS: &[Target] = &[
    Target {
        archives_directory: "x86_64-linux-glibc",
        ..linux("x86_64-linux", Architecture::X86_64, "x86_64-unknown-linux-gnu")
    },
    Target {
        archives_directory: "aarch64-linux-glibc",
        ..linux("aarch64-linux", Architecture::Aarch64, "aarch64-unknown-linux-gnu")
    },
    Target {
        archives_directory: "riscv64-linux-glibc",
        ..linux("riscv64-linux", Architecture::Riscv64, "riscv64-unknown-linux-gnu")
    },
    none("x86_64-none", Architecture::X86_64, "x86_64-unknown-none-elf"),
    none("aarch64-none", Architecture::Aarch64, "aarch64-unknown-none-elf"),
    none("riscv64-none", Architecture::Riscv64, "riscv64-unknown-none-elf"),
    android("aarch64-android", Architecture::Aarch64, "aarch64-unknown-linux-android"),
    android("x86_64-android", Architecture::X86_64, "x86_64-unknown-linux-android"),
    android("riscv64-android", Architecture::Riscv64, "riscv64-unknown-linux-android"),
    windows("x86_64-windows", Architecture::X86_64, "x86_64-w64-windows-gnu"),
    windows("aarch64-windows", Architecture::Aarch64, "aarch64-w64-windows-gnu"),
    Target {
        system: System::Web,
        object_format: ObjectFormat::Wasm,
        linker_flavor: LinkerFlavor::Wasm,
        library_collection: &[],
        ..linux("wasm64-web", Architecture::Wasm64, "wasm64-unknown-unknown")
    },
    Target {
        checked_from: None,
        built_from: Some("P8"),
        ..none("riscv32-none", Architecture::Riscv32, "riscv32-unknown-none-elf")
    },
];

impl Target {
    /// The row `-target` names.
    pub fn find(name: &str) -> Option<&'static Self> {
        TARGETS.iter().find(|target| target.name == name)
    }

    /// The row of the machine `nya` runs on, `None` on a host R-012 has no target for.
    pub fn host() -> Option<&'static Self> {
        Self::find(&format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS))
    }

    /// The target of a program that names none: the host's, and where R-012 has no such target, the first.
    pub fn assumed() -> &'static Self {
        Self::host().unwrap_or(&TARGETS[0])
    }

    /// The size and alignment of a pointer.
    pub const fn pointer_bytes(&self) -> u32 {
        self.architecture.pointer_bytes()
    }

    /// The size of a function value, R-053: the address of its code, then that of its environment, at `pointer_bytes`.
    pub const fn function_bytes(&self) -> u32 {
        2 * self.pointer_bytes()
    }

    /// The largest size of a type, R-330: its bits fit the 64-bit count LLVM measures a type with, and where a pointer
    /// is 4 bytes a distance within it fits an `s32`.
    pub const fn type_bytes_max(&self) -> u64 {
        if self.pointer_bytes() == 4 { (1 << 31) - 1 } else { (1 << 61) - 1 }
    }

    /// The most values of an array, whatever their size, R-330: the largest `.count`, as wide as a pointer, R-012.
    pub const fn array_count_max(&self) -> u64 {
        u64::MAX >> (64 - 8 * self.pointer_bytes())
    }

    /// Whether C's `char` is unsigned, R-304: Arm and RISC-V have it so but on Windows.
    pub fn char_is_unsigned(&self) -> bool {
        let is_unsigned =
            matches!(self.architecture, Architecture::Aarch64 | Architecture::Riscv64 | Architecture::Riscv32);
        is_unsigned && self.system != System::Windows
    }

    /// The bytes of C's `long`, R-304: a pointer's, but for Windows.
    pub fn c_long_bytes(&self) -> u32 {
        if self.system == System::Windows { 4 } else { self.pointer_bytes() }
    }

    /// The bytes of C's `long double` and their alignment, R-304: a `double`'s on Windows on Arm.
    pub fn c_long_double_bytes(&self) -> u32 {
        if self.system == System::Windows && self.architecture == Architecture::Aarch64 { 8 } else { 16 }
    }

    /// Whether an object types each C function it imports, so the program calls one by one signature alone.
    pub fn imports_are_typed(&self) -> bool {
        self.object_format == ObjectFormat::Wasm
    }
}
