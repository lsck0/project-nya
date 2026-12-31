//! `examples/hello_sdl/main.nl`: its two shaders draw the triangle on a device without a window, and the binding of SDL
//! it draws through says what SDL's headers say. `tests/shipped/` builds and runs the program itself.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use frontend::check::{EnumSignature, FieldSignature, SignatureKind, Type};
use frontend::database::{Database, Declaration, declaration_name, name_text};
use frontend::layout::LayoutKind;
use frontend::loader::Loaded;
use harness::sim::{Platform, ProcessCommand};

use crate::BUILD_DIRECTORY;
use crate::codegen_spirv::body::{draw_run, readers_take};
use crate::lower::shader::{declaration_lower, program_load};

const EXAMPLE_PATH: &str = "examples/hello_sdl/main.nl";
const HEADERS: &str = "#include <SDL3/SDL.h>\n#include <stddef.h>\n";
const SDL_INCLUDE: &str = "vendor/sdl/include";
/// What `lib/bindings/sdl.ni` declares, its enums and its records that C names.
const DECLARATION_COUNT: usize = 2842;
const ENUM_COUNT: usize = 100;
const RECORD_COUNT: usize = 125;

fn example_load() -> Loaded {
    let source = Platform::real().files.read(Path::new(EXAMPLE_PATH)).expect("the example reads");
    program_load(std::str::from_utf8(&source).expect("the example is UTF-8"))
}

#[test]
fn the_triangles_shaders_draw_it_on_a_device() {
    const SIDE: usize = 16;
    let program = example_load();
    let [vertex, fragment] = ["triangle_vertex", "triangle_fragment"].map(|name| {
        let shader = declaration_lower(&program, name).unwrap_or_else(|| panic!("`{name}` is an entry"));
        readers_take(name, &shader).unwrap_or_else(|error| panic!("{error}"));
        shader
    });
    // The runner's fourth corner is the third again, so its strip is this one triangle.
    let drawn = draw_run(&Platform::real(), "triangle", [&vertex, &fragment], (SIDE, "-"), "index");
    let pixel = |row: usize, column: usize| {
        let start = 4 * (row * SIDE + column);
        [drawn[start], drawn[start + 1], drawn[start + 2], drawn[start + 3]]
    };
    for (row, column) in [(0, 0), (0, 15), (15, 0), (15, 15), (4, 3), (4, 12)] {
        assert_eq!(pixel(row, column), [0; 4], "row {row}, column {column} is outside the triangle");
    }
    let [top, right, left] = [(4, 8), (12, 11), (12, 4)].map(|(row, column)| pixel(row, column));
    for inside in [top, right, left, pixel(9, 8)] {
        assert_eq!(inside[3], 255, "{inside:?} is opaque");
    }
    assert!(top[0] > 150 && top[1] < 100 && top[2] < 100, "the top corner is red: {top:?}");
    assert!(right[2] > 150 && right[0] < 100 && right[1] < 100, "the right corner is blue: {right:?}");
    assert!(left[1] > 150 && left[0] < 100 && left[2] < 100, "the left corner is green: {left:?}");
}

/// Has clang check what `assertions` says of SDL's headers.
fn clang_agrees(name: &str, assertions: &str) {
    let platform = Platform::real();
    let path = Path::new(BUILD_DIRECTORY).join(format!("{name}.c"));
    platform.files.write(&path, format!("{HEADERS}{assertions}").as_bytes()).expect("the C file writes");
    let arguments = ["-std=c23", "-fsyntax-only", "-I", SDL_INCLUDE, path.to_str().expect("the path is UTF-8")];
    let command = ProcessCommand {
        program: PathBuf::from(fuzz::differential::CLANG),
        arguments: arguments.map(str::to_owned).to_vec(),
        directory: None,
        environment: Vec::new(),
    };
    let checked = platform.processes.run(&command).expect("clang runs");
    assert_eq!(checked.code, Some(0), "{}", String::from_utf8_lossy(&checked.stderr));
}

/// A program that names nothing of SDL's binding, and the binding's declarations.
fn binding_load() -> (Loaded, Vec<Declaration>) {
    let mut program = program_load("scope main;\n\nconst sdl := scope \"sdl\";\n\nconst main := fn() { };\n");
    program.database.libraries_install(BTreeSet::from(["sdl".to_owned()]));
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let binding = files.find(|&file| database.path(file).ends_with("sdl.ni")).expect("the program imports it");
    let declarations = database.declarations(binding);
    (program, declarations)
}

/// The size, alignment and offsets the compiler gives the records of `lib/bindings/sdl.ni` are C's, R-058, R-227, and
/// so are the integers of its enums, R-037.
#[test]
fn the_types_of_sdls_binding_are_as_clang_has_them() {
    let (program, declarations) = binding_load();
    let database = &program.database;
    let mut records: Vec<CRecord> = Vec::new();
    let mut assertions = String::new();
    let mut enum_count = 0;
    for declaration in declarations {
        let signature = database.declaration_signature(declaration);
        if let SignatureKind::Enum(enumeration) = &signature.kind {
            assertions.push_str(&enum_assertions(database, declaration, enumeration));
            enum_count += 1;
        }
        records.extend(record_read(database, declaration));
    }
    let named: Vec<&str> = records.iter().map(|record| record.name.as_str()).collect();
    let mut record_count = 0;
    for record in records.iter().filter(|record| !is_anonymous(&record.name, &named)) {
        record.assertions_write(&mut assertions);
        record_count += 1;
    }
    assert_eq!((enum_count, record_count), (ENUM_COUNT, RECORD_COUNT), "every type of the binding is asserted");
    clang_agrees("sdl_layout", &assertions);
}

/// Every declaration of SDL's binding checks without an error: the constants, the types and the functions with every
/// type that crosses to C, R-303.
#[test]
fn every_declaration_of_sdls_binding_checks() {
    let (program, declarations) = binding_load();
    let database = &program.database;
    assert_eq!(declarations.len(), DECLARATION_COUNT, "the binding is read whole");
    for declaration in declarations {
        let signature = database.declaration_signature(declaration);
        let messages: Vec<&str> = signature.diagnostics.iter().map(|error| error.message.as_str()).collect();
        assert_eq!(messages, Vec::<&str>::new(), "{}", declaration_name(database, declaration));
    }
}

/// What clang has to find true for an enum of the binding to be C's: its size, and the integer of each name.
fn enum_assertions(database: &Database, declaration: Declaration, enumeration: &EnumSignature) -> String {
    let mut assertions = String::new();
    let name = declaration_name(database, declaration);
    let size = enumeration.backing.bytes();
    writeln!(assertions, "_Static_assert(sizeof({name}) == {size}, \"{name}\");").expect("a string takes it");
    for value in enumeration.values.iter() {
        let value_name = name_text(database, value.name);
        let integer = enumeration.backing.integer(value.bits);
        writeln!(assertions, "_Static_assert({value_name} == {integer}, \"{value_name}\");")
            .expect("a string takes it");
    }
    assertions
}

/// A field of a record, its name as C has it.
struct CField {
    name: String,
    offset: u64,
    size: u64,
}

/// A struct or a union of a binding as the compiler lays it out.
struct CRecord {
    name: String,
    size: u64,
    align: u32,
    fields: Vec<CField>,
}

/// The record a declaration of a binding is, `None` for a type without fields and for what is no type.
fn record_read(database: &Database, declaration: Declaration) -> Option<CRecord> {
    let signature = database.declaration_signature(declaration);
    let (SignatureKind::Struct(fields) | SignatureKind::CUnion(fields)) = &signature.kind else { return None };
    if fields.is_empty() || fields.iter().any(|field| field.field_type.is_error()) {
        return None;
    }
    let layout = database.type_layout(Type::named(database, declaration));
    let offset_of = |index: usize| {
        if layout.kind == LayoutKind::Overlaid {
            return 0;
        }
        let LayoutKind::Struct { offsets } = &layout.kind else { panic!("a record has no layout: {:?}", layout.kind) };
        offsets[index]
    };
    let field_read = |(index, field): (usize, &FieldSignature)| CField {
        // A word of nya's got a `_` behind it, R-304.
        name: name_text(database, field.name).trim_end_matches('_').to_owned(),
        offset: offset_of(index),
        size: database.type_layout(field.field_type).size,
    };
    Some(CRecord {
        name: declaration_name(database, declaration).to_owned(),
        size: layout.size,
        align: layout.align,
        fields: fields.iter().enumerate().map(field_read).collect(),
    })
}

/// Whether the binder named a record after the one that holds it, since C gives it no name.
fn is_anonymous(record: &str, named: &[&str]) -> bool {
    named.iter().any(|holder| record.strip_prefix(holder).is_some_and(|rest| rest.starts_with('_')))
}

impl CRecord {
    fn assertions_write(&self, assertions: &mut String) {
        let Self { name, size, align, fields } = self;
        writeln!(assertions, "_Static_assert(sizeof({name}) == {size} && _Alignof({name}) == {align}, \"{name}\");")
            .expect("a string takes it");
        for CField { name: field, offset, size } in fields {
            writeln!(
                assertions,
                "_Static_assert(offsetof({name}, {field}) == {offset} && \
                 sizeof((({name} *)0)->{field}) == {size}, \"{name}.{field}\");"
            )
            .expect("a string takes it");
        }
    }
}
