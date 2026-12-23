//! The safe clang facade: one C header read by the linked clang for one target into flat tables, R-304, by the C++
//! shim `clang.cpp`, which names clang's types. Every file clang opens is asked of the caller, so a bind on a simulated
//! file system reads that one alone.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;

/// The devenv's clang resource headers and C library headers, which `build.rs` records.
// temporary(devenv_c_headers): until P8
pub const CLANG_HEADERS: &str = env!("NYA_CLANG_HEADERS");
/// See `CLANG_HEADERS`: glibc's, for `x86_64-linux` alone.
// temporary(devenv_c_headers): until P8
pub const C_LIBRARY_HEADERS: &str = env!("NYA_C_LIBRARY_HEADERS");

/// What stands before a local function's name in its wrapper's.
pub const WRAPPER_PREFIX: &str = "nya_inline_";
/// No row, no file or no width.
pub const NONE: u32 = u32::MAX;

/// Bytes of `Header::text`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Text {
    pub start: u32,
    pub length: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Symbol {
    pub name: Text,
    /// A row of `Header::files`, `NONE` for a declaration of clang's own.
    pub file: u32,
    /// Its first byte in the file.
    pub offset: u32,
    /// Grows in include order over all files.
    pub order: u32,
    bound: u32,
}

impl Symbol {
    /// Whether it is declared under the include root.
    pub fn is_bound(self) -> bool {
        self.bound != 0
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeKind {
    /// `Type::text` is C's own spelling.
    Unsupported,
    Void,
    Bool,
    Char,
    SignedChar,
    UnsignedChar,
    Short,
    UnsignedShort,
    Int,
    UnsignedInt,
    Long,
    UnsignedLong,
    LongLong,
    UnsignedLongLong,
    Int128,
    UnsignedInt128,
    Float16,
    Float,
    Double,
    /// To the type `first`.
    Pointer,
    /// `count` elements of the type `first`.
    Array,
    /// A record's last field without a length.
    FlexibleArray,
    /// `count` lanes of the type `first`.
    Vector,
    /// `first` is the result, `second` the first of `count` rows of `Header::type_lists`.
    Function,
    /// `first` is a row of `Header::records`.
    Record,
    /// `first` is a row of `Header::enums`.
    Enum,
    /// `first` is a row of `Header::aliases`.
    Alias,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Type {
    pub kind: TypeKind,
    flags: u8,
    padding: u16,
    pub first: u32,
    pub second: u32,
    pub count: u32,
}

impl Type {
    /// Each of `flags` is one of `Type::CONST` and those behind it.
    pub const CONST: u8 = 1;
    pub const VOLATILE: u8 = 2;
    pub const VARIADIC: u8 = 4;
    /// A function called by another convention than the target's C one.
    pub const FOREIGN_CONVENTION: u8 = 8;
    /// A function whose declarations say nothing of its parameters, `int f()`.
    pub const UNPROTOTYPED: u8 = 16;
    /// A typedef whose own attribute aligns it less than its type.
    pub const UNDERALIGNED: u8 = 32;

    pub fn flags(self) -> u8 {
        self.flags
    }

    pub fn has(self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// C's spelling of an unsupported type.
    pub fn text(self) -> Text {
        Text { start: self.first, length: self.second }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub name: Text,
    pub offset_bits: u64,
    pub type_id: u32,
    /// A bit-field's width, else `NONE`.
    pub bits: u32,
    /// Its type's, not a bit-field's own.
    pub size_bytes: u64,
    /// The alignment it asks for by itself, by its own attribute or its typedef's, and its type's alone.
    pub align_bytes: u32,
    pub type_align_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Record {
    pub symbol: Symbol,
    pub size_bytes: u64,
    pub align_bytes: u64,
    pub fields_start: u32,
    pub fields_count: u32,
    union: u8,
    complete: u8,
    irregular: u8,
    anonymous: u8,
    transparent: u32,
}

impl Record {
    /// Whether C passes it by value as its first field, a `transparent_union`.
    pub fn is_transparent(&self) -> bool {
        self.transparent != 0
    }

    pub fn is_union(&self) -> bool {
        self.union != 0
    }

    /// Whether the header gives its fields.
    pub fn is_complete(&self) -> bool {
        self.complete != 0
    }

    /// Whether an attribute or a zero-width bit-field moves a field from where C's own rules put it.
    pub fn is_irregular(&self) -> bool {
        self.irregular != 0
    }

    /// Whether neither a tag nor a typedef names it.
    pub fn is_anonymous(&self) -> bool {
        self.anonymous != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Enumerator {
    pub name: Text,
    /// Its two's complement bits.
    pub value: u64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Enum {
    pub symbol: Symbol,
    /// The integer type clang gives it, `NONE` for one only declared.
    pub integer: u32,
    pub enumerators_start: u32,
    pub enumerators_count: u32,
    anonymous: u32,
}

impl Enum {
    pub fn is_anonymous(&self) -> bool {
        self.anonymous != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Alias {
    pub symbol: Symbol,
    pub type_id: u32,
    alignment: u32,
}

impl Alias {
    /// Whether its own attribute aligns it less or more than its type.
    pub fn is_misaligned(&self) -> bool {
        self.alignment != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Function {
    pub symbol: Symbol,
    /// The symbol the linker sees.
    pub link_name: Text,
    /// C's definition of a function named `WRAPPER_PREFIX` and its name that calls it, for a local function of fixed
    /// parameters, else empty.
    pub wrapper: Text,
    pub type_id: u32,
    /// The first of its rows of `Header::parameters`.
    pub parameters_start: u32,
    pub parameters_count: u32,
    variable: u8,
    local: u8,
    constant: u8,
    padding: u8,
}

impl Function {
    /// Whether it is a variable, not a function.
    pub fn is_variable(&self) -> bool {
        self.variable != 0
    }

    /// Whether the header holds its body or it has internal linkage, so no library exports it.
    pub fn is_local(&self) -> bool {
        self.local != 0
    }

    /// Whether it is a variable C never writes.
    pub fn is_constant(&self) -> bool {
        self.constant != 0
    }
}

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MacroKind {
    FunctionLike,
    /// An object-like macro clang does not evaluate to a constant.
    Unevaluated,
    Integer,
    Float,
    String,
    /// A constant no other kind holds: a pointer, an infinity, a wide string, 128 bits.
    Formless,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Macro {
    pub symbol: Symbol,
    /// An integer's two's complement bits or an `f64`'s.
    pub bits: u64,
    /// A string's bytes, without its closing zero.
    pub text: Text,
    pub kind: MacroKind,
    /// Its value's type, `NONE` for a kind without a number.
    pub type_id: u32,
    /// The width of the `INT<n>_C` or `UINT<n>_C` it is written through, 0 for none.
    pub fixed_bits: u32,
    padding: u32,
}

/// An error clang found in the header.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Finding {
    pub message: Text,
    /// A row of `Header::files`, `NONE` for one outside every file.
    pub file: u32,
    pub offset: u32,
}

const _: () = assert!(size_of::<Text>() == 8);
const _: () = assert!(size_of::<Symbol>() == 24);
const _: () = assert!(size_of::<Type>() == 16);
const _: () = assert!(size_of::<Field>() == 40);
const _: () = assert!(size_of::<Record>() == 56);
const _: () = assert!(size_of::<Enumerator>() == 16);
const _: () = assert!(size_of::<Enum>() == 40);
const _: () = assert!(size_of::<Alias>() == 32);
const _: () = assert!(size_of::<Function>() == 56);
const _: () = assert!(size_of::<Macro>() == 56);
const _: () = assert!(size_of::<Finding>() == 16);

/// A header as clang reads it for one target: the declarations under its include root and every type they reach.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Header {
    text: Vec<u8>,
    pub files: Vec<Text>,
    pub types: Vec<Type>,
    pub type_lists: Vec<u32>,
    pub records: Vec<Record>,
    pub fields: Vec<Field>,
    pub enums: Vec<Enum>,
    pub enumerators: Vec<Enumerator>,
    pub aliases: Vec<Alias>,
    pub functions: Vec<Function>,
    /// The parameters' names, empty for one without.
    pub parameters: Vec<Text>,
    pub macros: Vec<Macro>,
    pub findings: Vec<Finding>,
}

impl Header {
    pub fn bytes(&self, text: Text) -> &[u8] {
        &self.text[text.start as usize..][..text.length as usize]
    }

    /// The text of a name or a message; every one clang writes is UTF-8, and other bytes read as none.
    pub fn text(&self, text: Text) -> &str {
        std::str::from_utf8(self.bytes(text)).unwrap_or_default()
    }
}

/// What the caller holds at a path clang asks for.
pub enum HeaderFile {
    Missing,
    Directory,
    File(Arc<[u8]>),
}

#[repr(C)]
struct ForeignText {
    start: *const c_char,
    length: usize,
}

impl ForeignText {
    fn new(text: &str) -> Self {
        Self { start: text.as_ptr().cast(), length: text.len() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Slice {
    start: *const c_void,
    count: usize,
}

impl Slice {
    const EMPTY: Self = Self { start: std::ptr::null(), count: 0 };

    /// # Safety
    /// The slice is one the shim filled with rows of `Row`'s C twin, and its header is not yet freed.
    unsafe fn copy<Row: Copy>(self) -> Vec<Row> {
        if self.count == 0 {
            return Vec::new();
        }
        // SAFETY: `start` is a `std::vector`'s data of `count` rows by the caller's promise, aligned for its row.
        unsafe { std::slice::from_raw_parts(self.start.cast::<Row>(), self.count) }.to_vec()
    }
}

#[repr(C)]
struct Tables {
    text: Slice,
    files: Slice,
    types: Slice,
    type_lists: Slice,
    records: Slice,
    fields: Slice,
    enums: Slice,
    enumerators: Slice,
    aliases: Slice,
    functions: Slice,
    parameters: Slice,
    macros: Slice,
    findings: Slice,
}

impl Tables {
    const EMPTY: Self = Self {
        text: Slice::EMPTY,
        files: Slice::EMPTY,
        types: Slice::EMPTY,
        type_lists: Slice::EMPTY,
        records: Slice::EMPTY,
        fields: Slice::EMPTY,
        enums: Slice::EMPTY,
        enumerators: Slice::EMPTY,
        aliases: Slice::EMPTY,
        functions: Slice::EMPTY,
        parameters: Slice::EMPTY,
        macros: Slice::EMPTY,
        findings: Slice::EMPTY,
    };
}

#[repr(C)]
struct FileAnswer {
    bytes: *const c_char,
    length: usize,
    kind: u32,
}

const FILE_MISSING: u32 = 0;
const FILE_REGULAR: u32 = 1;
const FILE_DIRECTORY: u32 = 2;

type FileAsk = unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut FileAnswer);

unsafe extern "C" {
    fn nya_clang_header_read(
        header: ForeignText,
        root: ForeignText,
        arguments: *const *const c_char,
        argument_count: usize,
        ask: FileAsk,
        context: *mut c_void,
        tables: *mut Tables,
    ) -> *mut c_void;
    fn nya_clang_header_free(header: *mut c_void);
}

/// The caller's `ask`, the bytes it gave, kept until clang is done with them, and the first panic it raised.
struct Asked<'ask> {
    ask: &'ask dyn Fn(&str) -> HeaderFile,
    kept: Vec<Arc<[u8]>>,
    panic: Option<Box<dyn Any + Send>>,
}

unsafe extern "C" fn file_ask(context: *mut c_void, path: *const c_char, length: usize, answer: *mut FileAnswer) {
    // SAFETY: `header_read` passes its `RefCell<Asked>` as the context, and it outlives the call that calls back.
    let asked = unsafe { &*context.cast::<RefCell<Asked<'_>>>() };
    // SAFETY: the shim gives a path's `length` bytes, alive for this call.
    let path = unsafe { std::slice::from_raw_parts(path.cast::<u8>(), length) };
    let mut asked = asked.borrow_mut();
    let mut given = FileAnswer { bytes: std::ptr::null(), length: 0, kind: FILE_MISSING };
    // After a panic every file is missing, so clang ends soon and `header_read` raises it again.
    if asked.panic.is_none()
        && let Ok(path) = std::str::from_utf8(path)
    {
        let ask = asked.ask;
        match catch_unwind(AssertUnwindSafe(|| ask(path))) {
            Ok(HeaderFile::Missing) => {}
            Ok(HeaderFile::Directory) => given.kind = FILE_DIRECTORY,
            Ok(HeaderFile::File(bytes)) => {
                given = FileAnswer { bytes: bytes.as_ptr().cast(), length: bytes.len(), kind: FILE_REGULAR };
                asked.kept.push(bytes);
            }
            Err(panic) => asked.panic = Some(panic),
        }
    }
    // SAFETY: the shim's answer is a local of the calling frame.
    unsafe { answer.write(given) };
}

/// Reads the header at the absolute path `header` with `arguments`, `clang -cc1`'s own, which name the target and the
/// include directories; a declaration in a file under `root` is bound. Clang opens no file but through `ask`.
pub fn header_read(header: &str, root: &str, arguments: &[String], ask: &dyn Fn(&str) -> HeaderFile) -> Header {
    // No argument the binder writes holds a zero byte; one that did would end there, as on a command line.
    let texts: Vec<CString> = arguments
        .iter()
        .map(|argument| CString::new(argument.split('\0').next().unwrap_or_default()).unwrap_or_default())
        .collect();
    let pointers: Vec<*const c_char> = texts.iter().map(|text| text.as_ptr()).collect();
    let asked = RefCell::new(Asked { ask, kept: Vec::new(), panic: None });
    let mut tables = Tables::EMPTY;
    // SAFETY: every pointer is to a local that outlives the call, and `file_ask` matches the context it is given.
    let handle = unsafe {
        nya_clang_header_read(
            ForeignText::new(header),
            ForeignText::new(root),
            pointers.as_ptr(),
            pointers.len(),
            file_ask,
            (&raw const asked).cast_mut().cast(),
            &raw mut tables,
        )
    };
    // SAFETY: the shim filled each slice with the C twin of the row it is copied as, the sizes asserted on both sides
    // and every enum's values the shim's own, and `handle` still owns them.
    let read = unsafe {
        Header {
            text: tables.text.copy(),
            files: tables.files.copy(),
            types: tables.types.copy(),
            type_lists: tables.type_lists.copy(),
            records: tables.records.copy(),
            fields: tables.fields.copy(),
            enums: tables.enums.copy(),
            enumerators: tables.enumerators.copy(),
            aliases: tables.aliases.copy(),
            functions: tables.functions.copy(),
            parameters: tables.parameters.copy(),
            macros: tables.macros.copy(),
            findings: tables.findings.copy(),
        }
    };
    // SAFETY: `handle` came from `nya_clang_header_read` and is freed once.
    unsafe { nya_clang_header_free(handle) };
    if let Some(panic) = asked.into_inner().panic {
        resume_unwind(panic);
    }
    read
}
