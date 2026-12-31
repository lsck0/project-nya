//! `crates/backend/src/bind.rs`, `nya bind` over C, R-227, R-304: every form it writes against its text; the headers of SDL3, which `nya` ships, those of ufbx and Box3D, as
//! nyangine vendors them with their `SOURCE`, R-302, and generated headers, each bound record written back as a C
//! struct from the `.ni` alone, so clang, compiling it beside the header, holds every size, alignment and offset of it
//! to its own, and raylib's functions held to their declarations the same way; and each file of `lib/bindings/` as the
//! header it was written from gives it. Every interface is held to `nya check`, and the C of the inline functions to
//! clang.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::bind::{Binding, Interface, TARGETS, WRAPPERS_EXTENSION, clang_arguments, header_bind};
use frontend::diagnostic::{Code, FileId, Severity};
use frontend::format::format;
use frontend::lang::{CNumber, LongDouble, c_number};
use frontend::loader::LIBRARY_VARIABLE;
use frontend::syntax::{TokenKind, parse};
use fuzz::checkout::std_write;
use fuzz::differential::{CLANG, process_run};
use fuzz::generate_header::{header_random, platform_with_clang_headers};
use harness::crash::panic_resume;
use harness::jobs::{ThreadExecutor, map};
use harness::sim::{
    Faults, Platform, Random, Seed, SeededTest, SimulatedConsole, SimulatedEnvironment, directory_copy, files_remove,
    seeded_run,
};
use harness::target::Target;

/// Where the proofs over the real C library are written, under the build's own directory.
const PROOF_DIRECTORY: &str = "target/bind_proofs";
/// The one header of raylib its binding is written from.
const RAYLIB_HEADER: &str = "vendor/raylib/src/raylib.h";

fn bind(platform: &Platform, header: &Path) -> Binding {
    header_bind(platform, &ThreadExecutor::new(4), header).unwrap_or_else(|error| panic!("{error}"))
}

/// The binding of one simulated header `/project/<name>.h`.
pub fn bind_text(name: &str, header: &str) -> Binding {
    let platform = platform_with_clang_headers();
    let path = PathBuf::from(format!("/project/{name}.h"));
    platform.files.write(&path, header.as_bytes()).expect("the simulated file system writes");
    bind(&platform, &path)
}

fn text_of<'binding>(binding: &'binding Binding, file_name: &str) -> &'binding str {
    let found = binding.interfaces.iter().find(|interface| interface.file_name == file_name);
    found
        .map(|interface| interface.text.as_str())
        .unwrap_or_else(|| panic!("no {file_name}: {:?}", binding.diagnostics))
}

fn is_formatted(text: &str, stem: &str) -> Result<(), String> {
    let tree = parse(text.as_bytes(), FileId(0), stem);
    if !tree.diagnostics.is_empty() {
        return Err(format!("the interface does not parse: {:?}\n{text}", tree.diagnostics));
    }
    match format(text.as_bytes(), FileId(0), stem) {
        Ok(formatted) if formatted == text.as_bytes() => Ok(()),
        other => Err(format!("the interface is not formatted: {:?}\n{text}", other.map(String::from_utf8))),
    }
}

// ------------------------------------------------------------------------------------------------------------- forms

/// Every form of R-304 once, on every target alike but where it says so.
const FORMS_HEADER: &str = r#"
#include <stdint.h>
#include <stddef.h>
typedef struct Opaque Opaque;
typedef uint32_t FormsFlags;
#define FORMS_LIMIT 16
#define FORMS_WIDE UINT64_C(0x20)
#define FORMS_NAME "a \"name\""
#define FORMS_TWICE(x) ((x) * 2)
#define FORMS_ATTRIBUTE __attribute__((unused))
typedef enum FormsKind { FORMS_NONE, FORMS_SOME = 4, FORMS_ALSO = 4 } FormsKind;
enum { FORMS_UNNAMED = 7 };
typedef struct FormsList { struct FormsList **data; size_t count; } FormsList;
typedef struct FormsVector { union { struct { float x, y; }; float v[2]; }; } FormsVector;
typedef struct FormsRecord {
    char name[8];
    const char *title;
    void *data;
    FormsKind kind;
    unsigned int low : 3;
    unsigned int high : 5;
    int32_t grid[2][3];
    void (*done)(void *user, int count);
} FormsRecord;
#pragma pack(push, 1)
typedef struct FormsPacked { char tag; int count; } FormsPacked;
#pragma pack(pop)
typedef union FormsEvent { uint32_t type; FormsRecord record; } FormsEvent;
extern const FormsVector forms_origin;
extern int forms_count;
Opaque *forms_open(const char *path, FormsFlags in);
int forms_print(const char *format, ...);
int forms_unpack(FormsPacked packed);
static inline float forms_get(const FormsVector *vector, size_t index) { return vector->v[index]; }
"#;

const FORMS_INTERFACE: &str = r#"
@opaque
pub const Opaque := struct {};

pub const FormsFlags := u32;
pub const FORMS_LIMIT := 16;
pub const FORMS_WIDE: u64 = 32;
pub const FORMS_NAME: *u8 = "a \"name\"";

pub const FormsKind := enum open u32 {
    FORMS_NONE = 0;
    FORMS_SOME = 4;
};
pub const FormsKind.FORMS_ALSO: FormsKind = .FORMS_SOME;

pub const FORMS_UNNAMED: c_int = 7;

@c_layout
pub const FormsList := struct {
    data: ?*mut ?*mut FormsList = .none;
    count: u64 = 0;
};

@c_layout
pub const FormsVector := struct {
    @c_promoted anonymous_0: FormsVector_anonymous_0;
};

@c_union
pub const FormsVector_anonymous_0 := union {
    @c_promoted anonymous_0_: FormsVector_anonymous_0_anonymous_0_;
    v: c_float[2];
};

@c_layout
pub const FormsVector_anonymous_0_anonymous_0_ := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
};

@c_layout
pub const FormsRecord := struct {
    name: u8[8] = .{};
    title: ?*u8 = .none;
    data: ?*mut u8 = .none;
    kind: FormsKind = .FORMS_NONE;
    low: bits(3) = 0;
    high: bits(5) = 0;
    grid: s32[2][3] = .{};
    done: ?c_fn(fn(argument_0: ?*mut u8, argument_1: c_int)) = .none;
};

@c_layout
pub const FormsPacked := struct {
    bytes: u8[5] = .{};
};

@c_union
pub const FormsEvent := union {
    type: u32;
    record: FormsRecord;
};

@c_import(.{ library = "forms" })
pub const forms_origin: FormsVector;

@c_import(.{ library = "forms" })
pub const forms_open: fn(path: ?*u8, in_: FormsFlags) -> ?*mut Opaque;

@c_import(.{ library = "forms", variadic = true })
pub const forms_print: fn(format: ?*u8) -> c_int;

@c_import(.{ library = "forms", symbol = "nya_inline_forms_get" })
pub const forms_get: fn(vector: ?*FormsVector, index: u64) -> c_float;
"#;

#[test]
fn r304_every_form_binds_as_stated() {
    let binding = bind_text("forms", FORMS_HEADER);
    let text = text_of(&binding, "forms.ni");
    is_formatted(text, "forms").unwrap_or_else(|problem| panic!("{problem}"));
    let (_, body) = text.split_once("scope forms;\n").expect("the interface states its scope");
    assert_eq!(body, FORMS_INTERFACE, "the forms of the interface");
    interfaces_check("forms", &binding).unwrap_or_else(|problem| panic!("{problem}"));
    wrappers_prove("forms", FORMS_HEADER, &binding).unwrap_or_else(|problem| panic!("{problem}"));
    let wrappers = text_of(&binding, "forms.inline.c");
    assert!(
        wrappers.ends_with(
            "#include \"forms.h\"\n\nfloat nya_inline_forms_get(const FormsVector *nya_a0, size_t nya_a1) { return \
             (forms_get)(nya_a0, nya_a1); }\n"
        ),
        "the inline function has a definition a linker sees: {wrappers}"
    );
    // What is left out is told, but for a macro that is no constant.
    let told: Vec<&str> = binding.diagnostics.iter().map(|diagnostic| diagnostic.message.as_str()).collect();
    assert!(binding.diagnostics.iter().all(|found| found.severity == Severity::Warning), "{told:?}");
    for name in ["FORMS_TWICE", "FormsPacked", "forms_count", "forms_unpack"] {
        assert!(told.iter().any(|message| message.contains(&format!("`{name}`"))), "{name} is told: {told:?}");
    }
    assert!(!told.iter().any(|message| message.contains("FORMS_ATTRIBUTE")), "{told:?}");
}

/// A caller passes a function declared without parameter types what C promotes its arguments to, R-303.
#[test]
fn r303_a_wrapper_takes_what_its_import_passes() {
    let header = "static inline float half(x, y) float x; short y; { return x / y; }";
    let binding = bind_text("promoted", header);
    let interface = text_of(&binding, "promoted.ni");
    assert!(interface.contains("pub const half: fn(x: c_double, y: c_int) -> c_float;"), "{interface}");
    let wrappers = text_of(&binding, "promoted.inline.c");
    let half = "float nya_inline_half(double nya_a0, int nya_a1) { return (half)(nya_a0, nya_a1); }";
    assert!(wrappers.contains(half), "{wrappers}");
}

/// What the checker tells of an `extern const` variable, which R-304 imports and P8 brings, R-057.
const VARIABLE_IMPORTED: &str =
    "a constant that C defines is not supported yet: P8, `@c_import` declares a function until then";

/// Holds each interface of a binding to `nya check`, its library being C's own, since no other of these headers is
/// linked. It is the root file, since a program's check reads no more of an import than the program uses. One that waits
/// for a later phase, as bit-fields do, has its errors told before that and says so.
fn interfaces_check(name: &str, binding: &Binding) -> Result<(), String> {
    let library = Path::new("/toolchain");
    let named = (LIBRARY_VARIABLE.to_owned(), library.to_string_lossy().into_owned());
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(SimulatedEnvironment::new(Vec::new(), vec![named], 1)),
        ..Platform::simulated(Seed(0), Faults::NONE)
    };
    std_write(platform.files.as_ref(), &library.join("std"));
    let path = format!("/project/{name}.ni");
    for interface in binding.interfaces.iter().filter(|interface| interface.file_name.ends_with(".ni")) {
        let text = interface.text.replace(&format!("library = \"{name}\""), "library = \"c\"");
        platform.files.write(Path::new(&path), text.as_bytes()).expect("the simulated file system writes");
        let code = cli::run(&["check", &path, "-format", "short"].map(str::to_owned), &platform);
        let output = console.output();
        let told: Vec<&str> = std::str::from_utf8(&output)
            .expect("the diagnostics are text")
            .lines()
            .filter(|line| line.contains("error[") && !line.ends_with(VARIABLE_IMPORTED))
            .collect();
        let error = console.error();
        let waits = || String::from_utf8_lossy(&error).contains("not supported yet: P");
        if !told.is_empty() || !matches!(code, 0..=2) || (code == 2 && !waits()) {
            return Err(format!("{} does not check, exit code {code}: {told:?}\n{text}", interface.file_name));
        }
    }
    Ok(())
}

/// Generates code for the C of the inline functions of `<name>.h`, each file for the targets it says it is written
/// for: some of what C refuses it says only then.
fn wrappers_prove(name: &str, header: &str, binding: &Binding) -> Result<(), String> {
    let is_wrappers = |interface: &&Interface| interface.file_name.ends_with(WRAPPERS_EXTENSION);
    if !binding.interfaces.iter().any(|interface| is_wrappers(&interface)) {
        return Ok(());
    }
    let platform = Platform::real();
    let checkout = platform.environment.current_directory().expect("the working directory reads");
    let directory = checkout.join(PROOF_DIRECTORY).join(name);
    let files = platform.files.clone();
    files_remove(files.as_ref(), &directory).expect("an earlier run's files are removed");
    let write = |file_name: &str, text: &str| {
        files.write(&directory.join(file_name), text.as_bytes()).expect("the proof is written");
    };
    write(&format!("{name}.h"), header);
    let compile = {
        let directory = directory.clone();
        Arc::new(move |target: Target| {
            let clang = Path::new(CLANG);
            let mut words = vec!["-cc1".to_owned()];
            words.extend(clang_arguments(&target, ".").into_iter().filter(|word| word != "-fsyntax-only"));
            words.extend(["-emit-obj", "-o", "/dev/null", "proof.c"].map(str::to_owned));
            process_run(&platform, clang, &words, &directory)?
                .succeeded(clang)
                .map(drop)
                .map_err(|problem| format!("{}: {problem}", target.name))
        })
    };
    for wrappers in binding.interfaces.iter().filter(is_wrappers) {
        write("proof.c", &wrappers.text);
        let targets = TARGETS.iter().filter(|target| wrappers.text.contains(target.name)).copied().collect();
        for compiled in map(&ThreadExecutor::new(4), targets, compile.clone()) {
            compiled
                .unwrap_or_else(|record| panic_resume(record))
                .map_err(|problem| format!("{problem}\n{}", wrappers.text))?;
        }
    }
    files_remove(files.as_ref(), &directory).expect("the proof is removed");
    Ok(())
}

/// A read of a pipe or a device may never end, so none is read.
#[test]
fn r337_an_include_of_a_device_is_an_error() {
    let platform = Platform::real();
    let checkout = platform.environment.current_directory().expect("the working directory reads");
    let directory = checkout.join(PROOF_DIRECTORY).join("device");
    let header = directory.join("device.h");
    platform.files.write(&header, b"#include \"/dev/null\"\nint kept(void);\n").expect("the header is written");
    let found = bind(&platform, &header).diagnostics;
    files_remove(platform.files.as_ref(), &directory).expect("the header is removed");
    let is_told = found.iter().any(|error| error.message.contains("it is neither a file nor a directory"));
    assert!(is_told, "{found:?}");
    // The header itself may be one, as a shell's `<(...)` is.
    for header in ["/dev/null", "/dev/../dev/./null"] {
        assert_eq!(bind(&platform, Path::new(header)).diagnostics, []);
    }
}

#[test]
fn r304_a_header_no_target_compiles_is_an_error() {
    let binding = bind_text("broken", "typedef struct Broken { Missing field; } Broken;\n");
    assert_eq!(binding.interfaces, []);
    let found: Vec<_> = binding.diagnostics.iter().map(|found| (found.severity, found.code)).collect();
    assert_eq!(found, [(Severity::Error, Code::HeaderInvalid)], "once for every target alike");
}

/// Headers whose C has no direct form or a trap in it, each with lines of its interface and what is told of it.
const EDGES: &[(&str, &[&str], &[&str])] = &[
    // An array without a length still aligns and sizes its struct.
    (
        "struct Tail { int count; void *items[]; };",
        &["@align(8)\n@c_layout\npub const Tail := struct {\n    count: c_int = 0;\n};"],
        &["`Tail.items`"],
    ),
    // A typedef's own alignment, which an alias does not carry.
    (
        "typedef int Wide __attribute__((aligned(16)));\nstruct Held { char tag; Wide wide; };",
        &["@c_layout\npub const Held := struct {\n    tag: c_char = 0;\n    @align(16) wide: Wide = 0;\n};"],
        &["`Wide` is bound, but"],
    ),
    // C passes these two in different registers on aarch64, so each keeps its alignment where C has it.
    (
        "struct Inner { _Alignas(16) long long a; long long b; };\n\
         struct __attribute__((aligned(16))) Outer { long long a, b; };",
        &[
            "@c_layout\npub const Inner := struct {\n    @align(16) a: c_longlong = 0;\n    b: c_longlong = 0;\n};",
            "@align(16)\n@c_layout\npub const Outer := struct {\n    a: c_longlong = 0;",
        ],
        &[],
    ),
    ("extern const int renamed asm(\"other\");", &["symbol = \"other\" })\npub const renamed: c_int;"], &[]),
    // Tags and constants share a scope.
    (
        "enum { Color = 3 };\nstruct Color { int red; };",
        &["pub const Color: c_int = 3;", "pub const struct_Color := "],
        &[],
    ),
    // Two C names nya spells alike stay two, and whatever refers to one names that one.
    (
        "extern int in(void);\nextern int in_(void);",
        &["symbol = \"in\" })\npub const in__: fn() -> c_int;", "\" })\npub const in_: fn() -> c_int;"],
        &["another declaration has its name in nya, so it is `in__`"],
    ),
    (
        "struct opts { struct { int fd; } file; };\nstruct opts_file { char path[256]; long size; };",
        &[
            "    file: opts_file_ = .{};",
            "opts_file_ := struct {\n    fd: c_int",
            "opts_file := struct {\n    path: u8[256]",
        ],
        &[],
    ),
    (
        "typedef int struct_stat;\nstruct stat { int a[9]; };\nint stat(const char *p);\nvoid f(struct_stat x);\n\
         void g(struct stat *x);",
        &[
            "pub const struct_stat := c_int;",
            "struct_stat_ := struct {",
            "fn(x: struct_stat);",
            "x: ?*mut struct_stat_",
        ],
        &["`stat`"],
    ),
    ("struct words { int in; int in_; };", &["    in__: c_int = 0;\n    in_: c_int = 0;"], &["`words.in`"]),
    (
        "struct na\u{ef}ve { int gr\u{f6}\u{df}e; int ok; };",
        &["pub const struct_0 := struct {\n    unspelled_0: c_int = 0;\n    ok: c_int = 0;"],
        &["so it is `struct_0`", "so it is `unspelled_0`"],
    ),
    // Members of unnamed members share the outer struct's names, each unnamed member keeping its own.
    (
        "struct Deep { int in; union { struct { int in_; int kept; }; long whole; }; struct { int last; }; };",
        &[
            "    in_: c_int = 0;\n    @c_promoted anonymous_1: Deep_anonymous_1;\n    @c_promoted anonymous_2: Deep_anonymous_2 = .{};",
            "    @c_promoted anonymous_0: Deep_anonymous_1_anonymous_0;",
            "    in__: c_int = 0;\n    kept: c_int = 0;",
        ],
        &["so it is `in__`"],
    ),
    (
        "struct prom { union { int a; float b; }; int anonymous_0; };",
        &["    @c_promoted anonymous_0_: prom_anonymous_0_;\n    anonymous_0: c_int = 0;"],
        &[],
    ),
    // What clang declares by itself for a body is no function of the library.
    (
        "static inline int zeros(unsigned x) { int y; return __builtin_add_overflow(x, 1, &y) + __builtin_clz(x); }",
        &["pub const zeros: fn(x: c_uint) -> c_int;"],
        &[],
    ),
    // Every enum has a `from_value` of its own.
    ("enum Way { from_value };", &["    from_value_ = 0;"], &[]),
    ("enum Way { from_value, from_value_ };", &["    from_value__ = 0;\n    from_value_ = 1;"], &["`Way.from_value`"]),
    ("enum Truth : _Bool { NO, YES };", &["pub const Truth := enum open u8 {\n    NO = 0;\n    YES = 1;\n};"], &[]),
    // A tag without a body is told of as one with a body is.
    (
        "typedef int struct_stat;\nstruct stat;\nint stat(struct stat *s, struct_stat q);\ntypedef int enum_col;\n\
         enum col;\nint col(enum col *p);\nstruct na\u{ef}ve;\nvoid nv(struct na\u{ef}ve *p);\nenum \u{fc};",
        &["pub const struct_stat_ := struct {};", "pub const enum_col_ := struct {};", "p: ?*mut struct_1"],
        &["so it is `struct_stat_`", "so it is `enum_col_`", "so it is `struct_1`", "so it is `enum_1`"],
    ),
    // The last declaration of a function has what every one before it says.
    (
        "int proto();\nint proto(const char *name, int flags);\nint old();\nstatic inline int body() { return 1; }",
        &[
            "pub const proto: fn(name: ?*u8, flags: c_int) -> c_int;",
            "pub const old: fn() -> c_int;",
            "pub const body: fn()",
        ],
        &["`old` is bound, but not as C has it"],
    ),
    (
        "static inline int dbl(int x) { return x * 2; }\n#define dbl(x) (dbl(x) + 1)",
        &["pub const dbl: fn(x: c_int) -> c_int;"],
        &["the function-like macro over the declaration"],
    ),
    // A constant without a literal is told of; what clang does not evaluate is the dump's.
    (
        "#define ALL ((void *)-1)\n#define WIDE L\"abc\"\n#define BYTES \"\\xff\\xfe\"\n#define TENTH 0.1L\n\
         #define ENDLESS __builtin_inff()\n#define HUGE ((unsigned __int128)1 << 100)\nint call(void);\n\
         #define RENAMED call\n#define OTHER unknown",
        &["pub const call"],
        &["`ALL`", "`WIDE`", "`BYTES`", "`TENTH`", "`ENDLESS`", "`HUGE`"],
    ),
    (
        "extern const volatile int hardware;\nvoid poke(volatile unsigned *at);",
        &["pub const poke: fn(at: ?*mut c_uint);"],
        &["`hardware` is not bound", "`volatile`"],
    ),
    (
        "typedef int low __attribute__((aligned(1)));\nint read_low(const low *at);",
        &["pub const low := c_int;"],
        &["`low` is bound, but", "`read_low` is not bound"],
    ),
    (
        "typedef union { int *whole; float *real; } Any __attribute__((transparent_union));\nvoid any(Any any);",
        &["pub const Any := union {"],
        &["`any` is not bound"],
    ),
    // Each lies as a plainer struct does and is passed otherwise, and so is what holds it; a pointer to it is fine.
    (
        "struct Gap { float a; unsigned : 16; float b; };\nstruct Tail { float a, b; char last[]; };\n\
         typedef union { int *whole; float *real; } Any __attribute__((transparent_union));\n\
         struct Holds { Any any; };\nstruct Gaps { struct Gap gaps[2]; };\nstruct Outer { struct Tail tail; };\nstruct None { float a, b; char z[0]; };\n\
         struct Zero { float a; int : 0; float b; };\n\
         struct __attribute__((packed, aligned(16))) Pack { __int128 a; };\nvoid by_gap(struct Gap x);\n\
         void by_tail(struct Tail x);\nvoid by_holds(struct Holds x);\nvoid by_gaps(struct Gaps x);\nvoid by_outer(struct Outer x);\n\
         void by_none(struct None x);\nvoid by_zero(struct Zero x);\nvoid by_pack(struct Pack x);\n\
         struct Gap give_gap(void);\nvoid to_gap(struct Gap *x, struct Holds *y);",
        &["pub const to_gap: fn(x: ?*mut Gap, y: ?*mut Holds);", "    padding_1: bits(16) = 0;"],
        &[
            "`Tail.last`",
            "`None`",
            "`Zero`",
            "`Pack`",
            "`by_gap`",
            "`by_tail`",
            "`by_holds`",
            "`by_gaps`",
            "`by_outer`",
            "`by_none`",
            "`by_zero`",
            "`by_pack`",
            "`give_gap`",
        ],
    ),
    // A record a function it points to passes by value.
    (
        "struct Self { int (*call)(struct Self self); };\n#pragma pack(1)\nstruct Bytes { char a; int b; };\n\
         #pragma pack()\nstruct Late { void (*call)(struct Bytes); };",
        &["call: ?c_fn(fn(argument_0: Self) -> c_int) = .none;", "pub const Late := struct {\n    bytes: u8[8] = .{};"],
        &["`Bytes`", "`Late`"],
    ),
    ("enum Small : char { LOW = -1, NONE = 0 };", &["enum open s8 {\n    LOW = -1;"], &[]),
    (
        "enum Wide : unsigned __int128 { ONE = 1, BIG = (unsigned __int128)1 << 100 };\n\
         enum Deep : __int128 { LOW = -((__int128)1 << 64) };\nenum : unsigned __int128 { HUGE = (unsigned __int128)1 << 64 };\n\
         enum Fits : __int128 { LEAST = -1 };\nstruct Holds { enum Wide wide; };\nvoid takes(enum Wide wide);\n\
         void keeps(enum Fits fits);",
        &["pub const Fits := enum open s128 {\n    LEAST = -1;\n};", "    bytes: u8[16] = .{};", "fn(fits: Fits)"],
        &["`Wide` is not bound", "`Deep` is not bound", "`HUGE` is not bound", "`Holds`", "`takes` is not bound"],
    ),
    // Every file sees the prelude's names, so no scope declares one.
    (
        "struct Range { int a; };\ntypedef struct { struct Range *held; } Array;\nenum Branch { LEFT };\n\
         #define PRECEDENCE 3\nstruct walk { int next; };\nint String(Array *of);",
        &[
            "pub const Range_ := struct {",
            "    held: ?*mut Range_ = .none;",
            "pub const Array_ := struct {",
            "pub const Branch_ := enum",
            "pub const PRECEDENCE_ := 3;",
            "pub const walk := struct {",
            "symbol = \"String\" })\npub const String_: fn(of: ?*mut Array_) -> c_int;",
        ],
        &[],
    ),
    // A parameter and a member may have any name the scope or every file has.
    (
        "struct count { int count; int Range; int u8; int c_int; };\nenum Side { Slice, Array, Side, s32 };\n\
         int find(struct count *count, int Range, int find, int u8, int c_int, int bits, enum Side Side);\n\
         struct call { int (*call)(int call, int Range); };\nstatic inline int Kept(int Kept) { return Kept; }",
        &["pub const count := struct {", "pub const find: fn(", "pub const Kept: fn("],
        &[],
    ),
    // What no import can name or reach is told of.
    (
        "int _(const char *text);\nint main(void);\nint odd(void) __asm__(\"odd(name)\");\n\
         extern const int label __asm__(\".label\");\nstatic int helper(int x);\nstatic int helped(int x);\n\
         static int helped(int x) { return x; }\nextern _Thread_local const int slot;\nstruct Blank { int _; };",
        &["pub const helped: fn(x: c_int) -> c_int;", "pub const Blank := struct {\n    unspelled_0: c_int = 0;"],
        &["`_`", "`main`", "`odd`", "`label`", "`helper`", "`slot`", "`Blank._`"],
    ),
    // C++ would find each by its types; the first keeps the name and its own symbol.
    (
        "#define EACH __attribute__((overloadable))\nint EACH pick(int x);\nint EACH pick(int x);\nint EACH pick(float x);\n\
         static inline float EACH local(float x) { return x; }\nstatic inline int EACH local(int x) { return x; }",
        &[
            "symbol = \"_Z4picki\" })\npub const pick: fn(x: c_int) -> c_int;",
            "pub const local: fn(x: c_float) -> c_float;",
        ],
        &["`pick` is not bound", "`local` is not bound"],
    ),
    // One of them may go without the attribute, and has C's own symbol.
    (
        "float pick(float x) __attribute__((overloadable));\nint pick(int x);\nint pick(int x);",
        &["symbol = \"_Z4pickf\" })\npub const pick: fn(x: c_float) -> c_float;"],
        &["`pick` is not bound"],
    ),
    (
        "int pick(int x);\nfloat pick(float x) __attribute__((overloadable));",
        &["@c_import(.{ library = \"edges\" })\npub const pick: fn(x: c_int) -> c_int;"],
        &["`pick` is not bound"],
    ),
    // x86_64 passes a vector by the features of both sides, and every other target by its own rule.
    (
        "#ifdef __x86_64__\n#define AVX __attribute__((target(\"avx\")))\n\
         #define AVX512 __attribute__((target(\"avx512f\")))\n#else\n#define AVX\n#define AVX512\n#endif\n\
         typedef float four __attribute__((vector_size(16)));\ntypedef float eight __attribute__((vector_size(32)));\n\
         typedef float sixteen __attribute__((vector_size(64)));\n\
         static inline AVX four small(four x) { return x + x; }\n\
         static inline AVX eight twice(eight x) { return x + x; }\n\
         static inline AVX void taken(int y, eight *x, eight z) { *x = z; }\n\
         static inline AVX512 sixteen most(sixteen x) { return x + x; }\n\
         static inline AVX sixteen half(sixteen x) { return x + x; }\n\
         static inline eight plain(eight x) { return x + x; }",
        &["pub const small:", "pub const twice:", "pub const half:", "pub const plain:"],
        &["`twice`", "`taken`", "`most`"],
    ),
    // C refuses the call of a wrapper to some, a few of them only as it generates code.
    (
        "#define LOCAL static inline __attribute__\n#ifdef __x86_64__\n#define WIDE \"avx2\"\n#define OWN \"sse2\"\n\
         #elif defined(__aarch64__)\n#define WIDE \"sve2\"\n#define OWN \"neon\"\n#elif defined(__riscv)\n\
         #define WIDE \"arch=+v\"\n#define OWN \"arch=+m\"\n#else\n#define WIDE \"simd128\"\n#define OWN \"sign-ext\"\n\
         #endif\n\
         LOCAL((unavailable(\"use g\"))) int gone(int x) { return x; }\n\
         LOCAL((error(\"use g\"))) int failing(int x) { return x; }\n\
         LOCAL((diagnose_if(1, \"use g\", \"error\"))) int judged(int x) { return x; }\n\
         static inline int positive(int x) __attribute__((diagnose_if(x > 0, \"use g\", \"error\")));\n\
         static inline int positive(int x) { return x; }\n\
         static inline int picky(int x) __attribute__((enable_if(x > 0, \"use g\")));\n\
         static inline int picky(int x) { return x; }\n\
         LOCAL((always_inline, target(WIDE))) int wide(int x) { return x; }\n\
         LOCAL((deprecated(\"use g\"))) int old(int x) { return x; }\n\
         LOCAL((warning(\"use g\"))) int warned(int x) { return x; }\n\
         LOCAL((always_inline, target(OWN))) int own(int x) { return x; }\n\
         LOCAL((target(WIDE))) int called(int x) { return x; }",
        &["pub const positive:", "pub const old:", "pub const warned:", "pub const own:", "pub const called:"],
        &["`gone`", "`failing`", "`judged`", "`picky`", "`wide`"],
    ),
    (
        "_Noreturn void die(int code);\nvoid ended(void) __attribute__((noreturn));\nvoid returns(void);\n\
         static inline _Noreturn void stop(void) { for (;;) {} }",
        &[
            "pub const die: fn(code: c_int) -> noreturn;",
            "pub const ended: fn() -> noreturn;",
            "pub const returns: fn();",
            "pub const stop: fn() -> noreturn;",
        ],
        &[],
    ),
    (
        "_Noreturn int ends(void);",
        &["pub const ends: fn() -> c_int;"],
        &["`ends` is bound, but not as C has it: it never returns"],
    ),
    // No name of C's stands between a wrapper's parameters and what they mean.
    (
        "typedef struct { int v; } a0;\nstatic inline int two(int x, a0 y) { return x + y.v; }\n\
         static inline int a1(int x, int y) { return x + y; }\n\
         static inline int same(int x, __typeof__(x) y) { return x + y; }",
        &["pub const two: fn(x: c_int, y: a0) -> c_int;", "pub const a1:", "pub const same: fn(x: c_int, y: c_int)"],
        &[],
    ),
    // C cannot write a type without a name a second time, nor one that ends with the parameters it stands in.
    (
        "typedef struct { int v; } Named;\nstatic inline int named(Named *x) { return x->v; }\n\
         struct Kept { struct { int v; } inner; };\n\
         static inline int kept(struct Kept *x) { return x->inner.v; }\n\
         static inline int unnamed(struct { int v; } *x) { return x->v; }\n\
         static inline int chosen(enum { ON } x) { return x; }\n\
         static inline int reached(__typeof__(((struct Kept *)0)->inner) *x) { return x->v; }\n\
         static inline struct { int v; } *given(void) { return 0; }\n\
         static inline int called(int (*x)(struct { int v; } *)) { return x != 0; }\n\
         static inline int ended(struct Ended { int v; } *x) { return x->v; }",
        &["pub const named:", "pub const kept:"],
        &["`unnamed`", "`chosen`", "`reached`", "`given`", "`called`", "`ended`"],
    ),
    ("enum { FIRST = 1 };\n#define FIRST FIRST", &["pub const FIRST: c_int = 1;"], &[]),
    // A value that depends on where the macro is used is no constant.
    ("#define HERE __LINE__\n#define FILE_HERE (__FILE__)\n#define COUNT 2", &["pub const COUNT := 2;\n"], &[]),
    // A macro of literals alone has no type of its own, but one that names a type or a declaration has.
    (
        "#include <stdint.h>\n#define VIDEO 0x20u\n#define SAMPLER (1u << 1)\n#define BOTH (VIDEO | SAMPLER)\n\
         #define ALL (~0u)\n#define LOWEST (-1)\n#define LETTER 'a'\n#define LONG 1LL\n#define SMALL UINT32_C(5)\n\
         #define TENTH 0.1f\n#define QUARTER (1.0 / 4)\n#define PICKED (VIDEO > 3 ? 6 : 7)",
        &[
            "pub const VIDEO := 32;",
            "pub const SAMPLER := 2;",
            "pub const BOTH := 34;",
            "pub const ALL := 4294967295;",
            "pub const LOWEST := -1;",
            "pub const LETTER := 97;",
            "pub const LONG := 1;",
            "pub const SMALL := 5;",
            "pub const TENTH := 0.10000000149011612;",
            "pub const QUARTER := 0.25;",
            "pub const PICKED := 6;",
        ],
        &[],
    ),
    (
        "#include <stdint.h>\ntypedef uint32_t Flags;\nenum { FIRST = 1 };\n#define VIDEO ((unsigned)32)\n\
         #define MASK (~(Flags)0)\n#define BOTH (VIDEO | 1)\n#define SECOND (FIRST + 1)\n#define SIZE sizeof(int)\n\
         #define HALF ((float)0.5)\n#define WIDE INT64_C(7)",
        &[
            "pub const VIDEO: c_uint = 32;",
            "pub const MASK: Flags = 4294967295;",
            "pub const BOTH: c_uint = 33;",
            "pub const SECOND: c_int = 2;",
            "pub const SIZE: u64 = 4;",
            "pub const HALF: c_float = 0.5;",
            "pub const WIDE: s64 = 7;",
        ],
        &[],
    ),
    // An array of any length has a zero where its element does.
    (
        "enum Mode { ON = 1 };\nunion Either { int whole; float real; };\nstruct Lists {\n    int *pointers[300];\n    \
         enum Mode modes[2];\n    union Either either[2];\n};\nstruct Holds { struct Lists lists; };",
        &["pointers: (?*mut c_int)[300] = .{};", "modes: Mode[2];", "either: Either[2];", "lists: Lists;"],
        &[],
    ),
    // Zero names no value of the enum, so a caller writes the field.
    (
        "enum Mode { ON = 1 };\nstruct Uses { enum Mode mode; int count; };",
        &["pub const Uses := struct {\n    mode: Mode;\n    count: c_int = 0;\n};"],
        &[],
    ),
    ("enum Later;\nvoid later(enum Later *later);", &["@opaque\npub const Later := struct {};"], &[]),
    ("struct Sized { enum { SIZE = 4 } ; int held[SIZE]; };", &["pub const SIZE: c_int = 4;", "held: c_int[4]"], &[]),
    ("typedef __int128 Big;\nvoid big(Big big);", &["/// ABI-safe only with C that clang built.\n@c_import"], &[]),
    (
        "typedef unsigned char u8;\ntypedef long s64;\ns64 low(u8 a);",
        &["pub const s64_ := c_long;", "fn(a: u8) -> s64_;"],
        &[],
    ),
    (
        "#include <stdint.h>\ntypedef int64_t Pair __attribute__((vector_size(16)));\ntypedef float Four \
         __attribute__((vector_size(16)));\nvoid lanes(Pair *pair, Four *four);",
        &["pub const Pair := s64x2;", "pub const Four := f32x4;"],
        &[],
    ),
    ("void twice(int argument_1, int);", &["fn(argument_1: c_int, argument_1_: c_int)"], &[]),
];

#[test]
fn r304_no_declaration_is_lost_or_misplaced() {
    for (header, lines, told) in EDGES {
        let binding = bind_text("edges", header);
        let text = text_of(&binding, "edges.ni");
        assert!(!text.contains("HERE") && !text.contains("__builtin"), "{text}");
        for line in *lines {
            assert!(text.contains(line), "{header}\ngives `{line}`:\n{text}");
        }
        let messages: Vec<&str> = binding.diagnostics.iter().map(|found| found.message.as_str()).collect();
        assert_eq!(messages.len(), told.len(), "{header}\ntells {told:?}: {messages:?}");
        assert!(messages.iter().zip(*told).all(|(message, name)| message.contains(name)), "{messages:?}");
        assert!(binding.interfaces.iter().all(|interface| !interface.text.contains("/project")), "a path: {text}");
        interfaces_check("edges", &binding)
            .and_then(|()| wrappers_prove("edges", header, &binding))
            .unwrap_or_else(|problem| panic!("{header}\n{problem}"));
    }
}

/// Each of C's number types by the name R-304 gives it.
const C_NUMBER_NAMES: &[(&str, &str)] = &[
    ("char", "c_char"),
    ("signed char", "c_schar"),
    ("unsigned char", "c_uchar"),
    ("short", "c_short"),
    ("unsigned short", "c_ushort"),
    ("int", "c_int"),
    ("unsigned int", "c_uint"),
    ("long", "c_long"),
    ("unsigned long", "c_ulong"),
    ("long long", "c_longlong"),
    ("unsigned long long", "c_ulonglong"),
    ("float", "c_float"),
    ("double", "c_double"),
    ("long double", "c_longdouble"),
];

#[test]
fn r304_every_c_number_type_binds_to_its_own() {
    let mut header = String::from("struct Held {\n");
    for (c_type, name) in C_NUMBER_NAMES {
        let _ = writeln!(header, "    {c_type} held_{name};");
    }
    header.push_str("};\n");
    for (c_type, name) in C_NUMBER_NAMES {
        let _ = writeln!(header, "{c_type} turn_{name}({c_type} value, const {c_type} *others);");
    }
    header.push_str(
        "typedef int Four __attribute__((vector_size(16)));\nvoid lanes(Four *lanes);\nstruct Bytes { unsigned char \
         held[4]; long double wide[2]; };\n#define FLAG 4u\n#define WIDE 1.5L\n#define HALF 0.5f\n",
    );
    let binding = bind_text("numbers", &header);
    let text = text_of(&binding, "numbers.ni");
    for (_, name) in C_NUMBER_NAMES {
        let zero = match *name {
            "c_float" | "c_double" => " = 0.0",
            "c_longdouble" => "",
            _ => " = 0",
        };
        assert!(text.contains(&format!("    held_{name}: {name}{zero};\n")), "{name}: {text}");
        let pointee = if matches!(*name, "c_char" | "c_uchar") { "u8" } else { name };
        let turn = format!("turn_{name}: fn(value: {name}, others: ?*{pointee}) -> {name};");
        assert!(text.contains(&turn), "`{turn}`: {text}");
    }
    let lines =
        ["pub const Four := s32x4;", "held: u8[4] = .{};", "wide: c_longdouble[2];", "FLAG := 4;", "HALF := 0.5;"];
    for line in lines {
        assert!(text.contains(line), "`{line}`: {text}");
    }
    let messages: Vec<&str> = binding.diagnostics.iter().map(|found| found.message.as_str()).collect();
    assert!(
        matches!(messages.as_slice(), [only] if only.contains("`WIDE`")),
        "one constant has no literal: {messages:?}"
    );
    interfaces_check("numbers", &binding).expect("the binding checks");
}

/// The width, alignment and sign `language/core` gives each of C's number types on each target of R-012 are clang's.
#[test]
fn r304_each_targets_c_number_types_are_as_clang_has_them() {
    let mut header = String::new();
    for (c_type, name) in C_NUMBER_NAMES {
        let _ = writeln!(
            header,
            "#define SIZE_{name} ((int)sizeof({c_type}))\n#define ALIGN_{name} ((int)_Alignof({c_type}))\n\
             #define SIGN_{name} ((int)(({c_type})-1 < 0))"
        );
    }
    let binding = bind_text("widths", &header);
    let bound: Vec<&str> = binding.targets.iter().map(|target| target.name).collect();
    let rows: Vec<&str> = TARGETS.iter().map(|target| target.name).collect();
    assert_eq!(bound, rows, "clang read the header for each");
    for (target, row) in binding.targets.iter().zip(TARGETS) {
        let text: String = target.items.iter().map(|item| target.text_of(item)).collect();
        for (c_type, name) in C_NUMBER_NAMES {
            let number = c_number(row, c_type).unwrap_or_else(|| panic!("{}: no `{c_type}`", target.name));
            let (size, align, is_signed) = match number {
                CNumber::Scalar(scalar) => {
                    let is_signed = scalar.is_signed() || scalar.is_float();
                    (u64::from(scalar.bytes()), scalar.bytes(), is_signed)
                }
                CNumber::LongDouble(LongDouble { unit, count }) => {
                    (u64::from(unit.bytes()) * count, unit.bytes(), true)
                }
            };
            for line in [
                format!("SIZE_{name}: c_int = {size};"),
                format!("ALIGN_{name}: c_int = {align};"),
                format!("SIGN_{name}: c_int = {};", u8::from(is_signed)),
            ] {
                assert!(text.contains(&line), "{}: clang does not say `{line}`: {text}", target.name);
            }
        }
    }
}

/// What `clang` tells `-cc1` of a target's `char`, `long` and processor.
#[test]
fn r304_each_target_has_its_own_char() {
    let header = "#define OCTET ((char)200)\n#ifdef __CHAR_UNSIGNED__\n#define UNSIGNED 1\n#endif\n\
                  #if defined(__ARM_NEON) || defined(__SSE2__)\n#define VECTORS 1\n#endif\n\
                  enum Letter : char { FIRST = 97 };\nenum Whole : long { ONE = 1 };";
    for target in &bind_text("characters", header).targets {
        let text: String = target.items.iter().map(|item| target.text_of(item)).collect();
        let is_arm = target.name.starts_with("aarch64");
        let is_unsigned = (is_arm || target.name.starts_with("riscv64")) && !target.name.ends_with("windows");
        let octet = if is_unsigned { "OCTET: c_char = 200;" } else { "OCTET: c_char = -56;" };
        assert!(text.contains(octet) && text.contains("UNSIGNED") == is_unsigned, "{}: {text}", target.name);
        let letter = if is_unsigned { "Letter := enum open u8 {" } else { "Letter := enum open s8 {" };
        let whole =
            if target.name.ends_with("windows") { "Whole := enum open s32 {" } else { "Whole := enum open s64 {" };
        assert!(text.contains(letter), "{}: {text}", target.name);
        assert!(text.contains(whole), "{}: {text}", target.name);
        let has_vectors = is_arm || target.name.starts_with("x86_64");
        assert_eq!(text.contains("VECTORS"), has_vectors, "{}: {text}", target.name);
    }
}

/// A file reached by a path with `..` is known by its clean one, so what lies outside the include root stays out.
#[test]
fn r304_an_include_is_its_clean_path() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let header = Path::new("/project/include/up/main.h");
    let files: [(&Path, &str); 3] = [
        (header, "#include \"../up/../beside.h\"\n#include \"../../outside/far.h\"\n"),
        (Path::new("/project/include/beside.h"), "#define BESIDE(x) x\nint beside(void);\n"),
        (Path::new("/project/outside/far.h"), "typedef int row[3];\nint far(void);\n"),
    ];
    for (path, text) in files {
        platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
    }
    let binding = bind(&platform, header);
    let text = text_of(&binding, "main.ni");
    assert!(text.contains("pub const beside:") && !text.contains("far"), "{text}");
    let paths: Vec<&str> = binding.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["/project/include/beside.h"], "the warning's file");
    assert!(!binding.files[0].bytes.is_empty(), "and its text");

    let rows = "#include \"../../outside/far.h\"\nstruct Rows { row held[4]; };\n";
    platform.files.write(header, rows.as_bytes()).expect("the simulated file system writes");
    assert!(text_of(&bind(&platform, header), "main.ni").contains("held: c_int[4][3]"), "four rows of three");
}

// ----------------------------------------------------------------------------------------------------- clang's layouts

/// The C type of a scalar of the interface's.
fn scalar_c(name: &str) -> Option<&'static str> {
    Some(match name {
        "b8" => "_Bool",
        "s8" => "signed char",
        "u8" => "unsigned char",
        "s16" => "short",
        "u16" => "unsigned short",
        "s32" => "int",
        "u32" => "unsigned int",
        "s64" => "long long",
        "u64" => "unsigned long long",
        "f32" => "float",
        "f64" => "double",
        "c_char" => "char",
        "c_schar" => "signed char",
        "c_uchar" => "unsigned char",
        "c_short" => "short",
        "c_ushort" => "unsigned short",
        "c_int" => "int",
        "c_uint" => "unsigned int",
        "c_long" => "long",
        "c_ulong" => "unsigned long",
        "c_longlong" => "long long",
        "c_ulonglong" => "unsigned long long",
        "c_float" => "float",
        "c_double" => "double",
        "c_longdouble" => "long double",
        _ => return None,
    })
}

struct Record {
    align: Option<u64>,
    is_union: bool,
    fields: Vec<(String, String)>,
}

/// The types of an interface read back from its text, which the formatter gives one shape.
#[derive(Default)]
struct Types {
    records: BTreeMap<String, Record>,
    /// Each enum's integer and each alias' target.
    others: BTreeMap<String, String>,
    /// The records the binder named after their owner and field, which C has no name for.
    unnamed: BTreeSet<String>,
}

impl Types {
    fn read(interface: &str) -> Self {
        let mut types = Self::default();
        let mut align = None;
        let mut lines = interface.lines();
        while let Some(line) = lines.next() {
            if let Some(rest) = line.strip_prefix("@align(") {
                align = rest.trim_end_matches(')').parse().ok();
            }
            let Some((name, value)) = line.strip_prefix("pub const ").and_then(|line| line.split_once(" := ")) else {
                continue;
            };
            let name = name.to_owned();
            if let Some(integer) = value.strip_prefix("enum open ") {
                types.others.insert(name, integer.trim_end_matches(" {").to_owned());
            } else if matches!(value, "struct {" | "union {") {
                let mut fields = Vec::new();
                let mut field = String::new();
                for line in lines.by_ref().take_while(|line| *line != "};") {
                    field.push_str(line.trim());
                    if field.ends_with(';') && field.matches('(').count() == field.matches(')').count() {
                        let (name, rest) = field.split_once(": ").expect("a field has a type");
                        let rest = rest.split(" = ").next().unwrap_or_default().trim_end_matches(';');
                        // `@align(16) name: T` is the field `name` of the type `@align(16) T`.
                        let (align, name) = name.rsplit_once(' ').map_or(("", name), |(mark, name)| (mark, name));
                        let align = align.trim_end_matches("@c_promoted").trim_end();
                        let space = if align.is_empty() { "" } else { " " };
                        fields.push((name.to_owned(), format!("{align}{space}{rest}")));
                        field.clear();
                    }
                }
                types.records.insert(name, Record { align: align.take(), is_union: value == "union {", fields });
            } else if value != "struct {};" {
                types.others.insert(name, value.trim_end_matches(';').to_owned());
            }
        }
        let owned = |(owner, record): (&String, &Record)| -> Vec<String> {
            record.fields.iter().map(|(field, _)| format!("{owner}_{field}")).collect()
        };
        let owned: Vec<String> = types.records.iter().flat_map(owned).collect();
        types.unnamed = owned.into_iter().filter(|name| types.records.contains_key(name)).collect();
        types
    }

    /// `name` declared with the C twin of a type, each type it holds written first.
    fn declare(&self, written: &str, name: &str, out: &mut Twins) -> String {
        if let Some((align, written)) = written.strip_prefix("@align(").and_then(|rest| rest.split_once(") ")) {
            return format!("_Alignas({align}) {}", self.declare(written, name, out));
        }
        if written.starts_with('?') {
            return format!("void *{name}");
        }
        if let Some(bits) = written.strip_prefix("bits(") {
            return format!("unsigned int {name} : {}", bits.trim_end_matches(')'));
        }
        if let Some(at) = written.rfind(")[") {
            return self.declare(&written[1..at], &format!("{name}{}", &written[at + 1..]), out);
        }
        if let Some((element, sizes)) = written.split_once('[') {
            return self.declare(element, &format!("{name}[{sizes}"), out);
        }
        if let Some(scalar) = scalar_c(written) {
            return format!("{scalar} {name}");
        }
        if let Some(target) = self.others.get(written) {
            return self.declare(target, name, out);
        }
        self.twin_write(written, out);
        format!("twin_{written} {name}")
    }

    fn twin_write(&self, name: &str, out: &mut Twins) {
        if !out.written.insert(name.to_owned()) {
            return;
        }
        let record = self.records.get(name).unwrap_or_else(|| panic!("the interface has no `{name}`"));
        let fields: Vec<String> =
            record.fields.iter().map(|(field, written)| self.declare(written, field, out)).collect();
        let keyword = if record.is_union { "union" } else { "struct" };
        let align = record.align.map(|align| format!(" __attribute__((aligned({align})))")).unwrap_or_default();
        let _ = writeln!(out.text, "typedef {keyword}{align} {{ {}; }} twin_{name};", fields.join("; "));
        if !self.unnamed.contains(name) {
            for property in ["sizeof", "_Alignof"] {
                out.check(&format!("{property}({name}) == {property}(twin_{name})"));
            }
            self.offsets_check(name, name, "", "", out);
        }
    }

    /// Holds every field of `inner` to the header's, reached from the named record `outer` by a path of members; C
    /// skips an unnamed member on its path.
    fn offsets_check(&self, outer: &str, inner: &str, path: &str, twin_path: &str, out: &mut Twins) {
        for (field, written) in &self.records[inner].fields {
            let written =
                written.split_once(") ").filter(|_| written.starts_with('@')).map_or(&**written, |(_, own)| own);
            let is_made = field == "bytes" && self.records[inner].fields.len() == 1;
            if written.starts_with("bits(") || is_made || field.starts_with("padding_") {
                continue;
            }
            let twin = format!("{twin_path}{field}");
            let is_reserved = field.strip_suffix('_').is_some_and(|own| TokenKind::keyword(own.as_bytes()).is_some());
            let own = if is_reserved { &field[..field.len() - 1] } else { field };
            let is_unnamed = field.starts_with("anonymous_");
            if !is_unnamed {
                out.check(&format!("offsetof({outer}, {path}{own}) == offsetof(twin_{outer}, {twin})"));
            }
            if self.unnamed.contains(written) && written == format!("{inner}_{field}") {
                let path = if is_unnamed { path.to_owned() } else { format!("{path}{own}.") };
                self.offsets_check(outer, written, &path, &format!("{twin}."), out);
            }
        }
    }
}

#[derive(Default)]
struct Twins {
    text: String,
    written: BTreeSet<String>,
    checks: usize,
}

impl Twins {
    fn of(interface: &str) -> Self {
        let types = Types::read(interface);
        let mut twins = Self::default();
        for name in types.records.keys() {
            types.twin_write(name, &mut twins);
        }
        twins
    }

    fn check(&mut self, condition: &str) {
        let _ = writeln!(self.text, "_Static_assert({condition}, \"{condition}\");");
        self.checks += 1;
    }
}

/// The start of every function of a binding, up to its name's end.
const FUNCTION_START: &str = "pub const ";

/// `text` split at each comma that stands in no parenthesis or bracket.
fn list_split(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0_i32, 0);
    for (at, letter) in text.char_indices() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// Every C type that binds as `written`: an interface tells no `char *` from a `void *` or an `unsigned char *`, and no
/// `long` from a `long long`. The names of the header's own types stand for themselves.
fn types_c(written: &str) -> Vec<String> {
    let written = written.strip_prefix('?').unwrap_or(written);
    if let Some(pointee) = written.strip_prefix('*') {
        let (constant, pointee) = pointee.strip_prefix("mut ").map_or(("const ", pointee), |pointee| ("", pointee));
        let pointees = match pointee {
            "u8" => ["void", "char", "unsigned char"].map(str::to_owned).to_vec(),
            _ => types_c(pointee),
        };
        return pointees.iter().map(|pointee| format!("{constant}__typeof__({pointee}) *")).collect();
    }
    if let Some(function) = written.strip_prefix("c_fn(").and_then(|rest| rest.strip_suffix(')')) {
        return functions_c(function).iter().map(|function| format!("__typeof__({function}) *")).collect();
    }
    match written {
        "u64" => vec!["unsigned long".to_owned(), "unsigned long long".to_owned()],
        "s64" => vec!["long".to_owned(), "long long".to_owned()],
        _ => vec![scalar_c(written).unwrap_or(written).to_owned()],
    }
}

/// Every C function type that binds as `fn(<name>: <type>, ...) -> <type>`.
fn functions_c(written: &str) -> Vec<String> {
    let end = written.rfind(") -> ").unwrap_or_else(|| written.rfind(')').expect("a parameter list ends"));
    let result = written.get(end + ") -> ".len()..).unwrap_or("void");
    let mut lists = vec![String::new()];
    for parameter in list_split(&written["fn(".len()..end]) {
        let (_, parameter) = parameter.split_once(": ").expect("a parameter has a type");
        let types = types_c(parameter);
        let extended = lists.iter().flat_map(|list| {
            let comma = if list.is_empty() { "" } else { ", " };
            types.iter().map(move |c_type| format!("{list}{comma}{c_type}"))
        });
        lists = extended.collect();
    }
    let results = if result == "void" { vec!["void".to_owned()] } else { types_c(result) };
    let function = |result: &String, list: &String| {
        format!("__typeof__({result}) ({})", if list.is_empty() { "void" } else { list })
    };
    results.iter().flat_map(|result| lists.iter().map(move |list| function(result, list))).collect()
}

/// Holds every function of `interface` to its declaration in the header: how many parameters it has, their types in
/// order and its result's. A variadic one is held in what stands before its `...`.
fn calls_check(interface: &str, out: &mut Twins) -> usize {
    let mut checked = 0;
    let mut variadic = false;
    let mut lines = interface.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("@c_import") {
            variadic = line.contains("variadic = true");
        }
        let Some((name, written)) = line.strip_prefix(FUNCTION_START).and_then(|line| line.split_once(": fn(")) else {
            continue;
        };
        let mut written = format!("fn({written}");
        while !written.ends_with(';') {
            written.push(' ');
            written.push_str(lines.next().expect("a function ends in `;`").trim());
        }
        let mut types = functions_c(written.trim_end_matches(';'));
        if variadic {
            types.iter_mut().for_each(|c_type| c_type.replace_range(c_type.len() - 1.., ", ...)"));
        }
        let same: Vec<String> =
            types.iter().map(|c_type| format!("__builtin_types_compatible_p(__typeof__({name}), {c_type})")).collect();
        let _ = writeln!(out.text, "_Static_assert({}, \"the call of {name}\");", same.join(" || "));
        checked += 1;
    }
    checked
}

/// Clang's errors over a proof header, its messages with the target each stands for.
fn errors_of(binding: &Binding) -> Vec<&str> {
    let is_error = |found: &&frontend::diagnostic::Diagnostic| found.code == Code::HeaderInvalid;
    binding.diagnostics.iter().filter(is_error).map(|found| found.message.as_str()).collect()
}

/// Binds `<source>/<header>`, or the one header `source` is, and holds its records to clang's in a copy of the headers,
/// where the C of its inline functions compiles too, and its functions where `calls_min` of them are asked for.
fn library_prove(source: &str, header: &str, stem: &str, checks_min: usize, calls_min: usize) {
    let platform = Platform::real();
    let checkout = platform.environment.current_directory().expect("the working directory reads");
    let files = platform.files.as_ref();
    let source = checkout.join(source);
    let is_directory = files.read_dir(&source).is_ok();
    let binding = bind(&platform, &if is_directory { source.join(header) } else { source.clone() });
    let interface = text_of(&binding, &format!("{stem}.ni"));
    is_formatted(interface, stem).unwrap_or_else(|problem| panic!("{problem}"));
    interfaces_check(stem, &binding).unwrap_or_else(|problem| panic!("{problem}"));
    let mut twins = Twins::of(interface);
    assert!(twins.checks >= checks_min, "{stem} has {} layouts and offsets to check", twins.checks);
    if calls_min > 0 {
        let calls = calls_check(interface, &mut twins);
        assert!(calls >= calls_min, "{stem} has {calls} functions to check");
    }

    let directory = checkout.join(PROOF_DIRECTORY).join(stem);
    files_remove(files, &directory).expect("an earlier run's files are removed");
    if is_directory {
        directory_copy(files, &source, files, &directory).expect("the headers copy");
    } else {
        let bytes = files.read(&source).expect("the header reads");
        files.write(&directory.join(header), &bytes).expect("the header copies");
    }
    let root = if header.starts_with("include/") { directory.join("include") } else { directory.clone() };
    let included = header.trim_start_matches("include/");
    // The C of the header's inline functions, where it has any.
    let wrappers = binding.interfaces.iter().find(|interface| interface.file_name == format!("{stem}.inline.c"));
    let wrappers = wrappers.map_or("", |wrappers| wrappers.text.as_str());
    let prove = |twins: &Twins| {
        let text = format!("#include <stddef.h>\n#include \"{included}\"\n{wrappers}\n{}", twins.text);
        platform.files.write(&root.join("proof.h"), text.as_bytes()).expect("the proof is written");
        bind(&platform, &root.join("proof.h"))
    };
    let proof = prove(&twins);
    // The other targets have no C library headers yet, so only the host's compiles.
    let errors: Vec<&str> = errors_of(&proof).into_iter().filter(|error| !error.contains("file not found")).collect();
    assert_eq!(errors, [""; 0], "clang agrees with every layout and call of {stem}");
    assert!(!proof.interfaces.is_empty(), "the proof of {stem} compiled");
    twins.check("sizeof(int) == 5");
    assert!(!errors_of(&prove(&twins)).is_empty(), "a layout that differs is an error");
    files_remove(files, &directory).expect("the proof is removed");
}

#[test]
fn r304_sdl_layouts_are_clangs() {
    library_prove("vendor/sdl/include", "SDL3/SDL.h", "sdl", 900, 0);
}

#[test]
fn r304_ufbx_layouts_are_clangs() {
    library_prove("tests/bind/ufbx", "ufbx.h", "ufbx", 1000, 0);
}

#[test]
fn r304_box3d_layouts_are_clangs() {
    library_prove("tests/bind/box3d", "include/box3d/box3d.h", "box3d", 400, 0);
}

#[test]
fn r304_raylib_layouts_and_calls_are_clangs() {
    library_prove(RAYLIB_HEADER, "raylib.h", "raylib", 200, 550);
}

/// The preprocessor's condition for two targets whose layout rules differ, and the file each reads.
const PROVEN: &[(&str, &str)] = &[
    ("x86_64-linux", "__linux__) && defined(__x86_64__) && !defined(__ANDROID__"),
    ("x86_64-windows", "_WIN32) && defined(__x86_64__"),
];

#[test]
fn bind_random_headers_agree_with_clang() {
    let test = SeededTest { target: "backend", name: "bind::bind_random_headers_agree_with_clang", seeds_full: 400 };
    seeded_run(&test, |seed| {
        let header = header_random(&mut Random::from_seed(seed));
        let binding = bind_text("generated", &header);
        if !errors_of(&binding).is_empty() {
            return Err(format!("clang refuses the generated header: {:?}\n{header}", binding.diagnostics));
        }
        for interface in binding.interfaces.iter().filter(|interface| interface.file_name.ends_with(".ni")) {
            is_formatted(&interface.text, "generated")?;
        }
        interfaces_check("generated", &binding)?;
        wrappers_prove("generated", &header, &binding).map_err(|problem| format!("{header}\n{problem}"))?;
        let mut proof = format!("#include <stddef.h>\n{header}");
        for (pair, condition) in PROVEN {
            let own = format!("generated.{pair}.ni");
            let is_own = binding.interfaces.iter().any(|interface| interface.file_name == own);
            let interface = text_of(&binding, if is_own { &own } else { "generated.ni" });
            let _ = writeln!(proof, "#if defined({condition})\n{}#endif", Twins::of(interface).text);
        }
        let proven = bind_text("proof", &proof);
        match errors_of(&proven).as_slice() {
            [] => Ok(()),
            errors => Err(format!("clang disagrees: {errors:?}\n{proof}")),
        }
    });
}

// ---------------------------------------------------------------------------------------------------------- bindings/

/// Each binding of `lib/bindings/` and the C of its inline functions are what the vendored header gives today; `nya
/// bind <header>` writes them under `vendor/`, from where they move.
fn binding_is_its_header(header: &str, files_expected: &[&str]) {
    let platform = Platform::real();
    let checkout = platform.environment.current_directory().expect("the working directory reads");
    let binding = bind(&platform, &checkout.join(header));
    for interface in &binding.interfaces {
        let path = checkout.join("lib/bindings").join(&interface.file_name);
        let held = platform.files.read(&path).unwrap_or_default();
        assert!(held == interface.text.as_bytes(), "lib/bindings/{} is not what the header gives", interface.file_name);
    }
    let written: Vec<&str> = binding.interfaces.iter().map(|interface| interface.file_name.as_str()).collect();
    assert_eq!(written, files_expected);
}

#[test]
fn r403_sdl_binding_is_its_headers() {
    binding_is_its_header("vendor/sdl/include/SDL3/SDL.h", &["sdl.ni", "sdl.inline.c"]);
}

#[test]
fn r403_raylib_binding_is_its_headers() {
    binding_is_its_header(RAYLIB_HEADER, &["raylib.ni"]);
}

/// Each target's processor is the one clang's driver gives it: Android's riscv64 has the vector extension, R-304.
#[test]
fn a_header_sees_the_vector_extension_of_androids_riscv() {
    let binding = bind_text(
        "lanes",
        "#if defined(__riscv_vector) && defined(__riscv_zbb)\n#define LANES 4\n#else\n#define LANES 1\n#endif\n",
    );
    assert!(text_of(&binding, "lanes.riscv64-android.ni").contains("pub const LANES := 4;"));
    assert!(text_of(&binding, "lanes.ni").contains("pub const LANES := 1;"));
    assert_eq!(binding.interfaces.len(), 2, "no other target has it");
}
