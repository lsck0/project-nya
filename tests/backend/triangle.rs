//! `examples/triangle/main.nl`: its two shaders draw the triangle on a device without a window, and what it declares of
//! SDL is what SDL's headers say. `tests/shipped/` builds and runs the program itself.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use frontend::check::{FieldSignature, SignatureKind, Type};
use frontend::database::{Database, Declaration, declaration_name, name_text, supported};
use frontend::lang::Scalar;
use frontend::layout::LayoutKind;
use frontend::loader::Loaded;
use harness::sim::{Platform, ProcessCommand};

use crate::BUILD_DIRECTORY;
use crate::codegen_spirv::body::{draw_run, readers_take};
use crate::lower::shader::{declaration_lower, program_load};

const EXAMPLE_PATH: &str = "examples/triangle/main.nl";
const HEADERS: &str = "#include <SDL3/SDL.h>\n#include <stddef.h>\n";
/// How many declarations of SDL's binding name no enum in their signature.
const DECLARATIONS_WITHOUT_ENUM: usize = 2624;
const SDL_INCLUDE: &str = "vendor/sdl/include";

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
    assert!(top[0] > 200 && top[1] < 150, "the top corner is pink: {top:?}");
    assert!(right[2] > 200 && right[0] < 150, "the right corner is blue: {right:?}");
    assert!(left[0] > 200 && left[1] > 200 && left[2] < 150, "the left corner is yellow: {left:?}");
}

/// The C type or record that has the layout of the example's struct `name`: a field of the event is a key event's.
fn c_record_of(name: &str) -> &str {
    if name == "SDL_Event" { "SDL_KeyboardEvent" } else { name }
}

/// What clang has to find true for the declaration `name` to be SDL's.
fn assertions_write(program: &Loaded, name: &str, kind: &SignatureKind, written: Type, assertions: &mut String) {
    let database = &program.database;
    match kind {
        SignatureKind::Integer { value, .. } => {
            writeln!(assertions, "_Static_assert({name} == {value}, \"{name}\");").expect("a string takes it");
        }
        SignatureKind::Struct(fields) if !fields.is_empty() => {
            let layout = database.type_layout(written);
            let LayoutKind::Struct { offsets } = &layout.kind else { panic!("{name} has a layout: {layout:?}") };
            let (size, align) = (layout.size, layout.align);
            writeln!(
                assertions,
                "_Static_assert(sizeof({name}) == {size} && _Alignof({name}) == {align}, \"{name}\");"
            )
            .expect("a string takes it");
            let record = c_record_of(name);
            for (field, offset) in fields.iter().zip(offsets) {
                let field_name = name_text(database, field.name);
                if field_name == "rest" {
                    continue;
                }
                let size = database.type_layout(field.field_type).size;
                let place = format!("{record}.{field_name}");
                writeln!(
                    assertions,
                    "_Static_assert(offsetof({record}, {field_name}) == {offset} && \
                     sizeof((({record} *)0)->{field_name}) == {size}, \"{place}\");"
                )
                .expect("a string takes it");
                if field.field_type.as_scalar() == Some(Scalar::F32) {
                    writeln!(
                        assertions,
                        "_Static_assert(_Generic((({record} *)0)->{field_name}, float: 1, default: 0), \"{place}\");"
                    )
                    .expect("a string takes it");
                }
            }
        }
        _ => {}
    }
}

#[test]
fn the_triangle_declares_sdls_structs_and_constants_as_its_headers_do() {
    let program = example_load();
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let root = files.find(|&file| database.path(file).ends_with("main.nl")).expect("the program has its root file");
    let mut assertions = String::new();
    for declaration in database.declarations(root) {
        let name = declaration_name(database, declaration);
        if name.starts_with("SDL_") {
            let signature = database.declaration_signature(declaration);
            let written = Type::named(database, declaration);
            assertions_write(&program, name, &signature.kind, written, &mut assertions);
        }
    }
    let count = assertions.matches("_Static_assert").count();
    assert!(count > 100, "every constant, struct and field is asserted, not {count}:\n{assertions}");
    clang_agrees("triangle_layout", &assertions);
}

/// Has clang check what `assertions` says of SDL's headers.
fn clang_agrees(name: &str, assertions: &str) {
    let platform = Platform::real();
    let path = Path::new(BUILD_DIRECTORY).join(format!("{name}.c"));
    platform.files.write(&path, format!("{HEADERS}{assertions}").as_bytes()).expect("the C file writes");
    let arguments = ["-std=c23", "-fsyntax-only", "-I", SDL_INCLUDE, path.to_str().expect("the path is UTF-8")];
    let command = ProcessCommand {
        program: PathBuf::from("clang"),
        arguments: arguments.map(str::to_owned).to_vec(),
        directory: None,
        environment: Vec::new(),
    };
    let checked = platform.processes.run(&command).expect("clang runs");
    assert_eq!(checked.code, Some(0), "{}", String::from_utf8_lossy(&checked.stderr));
}

/// The size, alignment and offsets the compiler gives the records of `lib/bindings/sdl.ni` are C's, R-058, R-227.
#[test]
fn the_records_of_sdls_binding_lie_as_clang_lays_them() {
    let program = program_load("scope main;\n\nconst sdl := scope \"sdl\";\n\nconst main := fn() { };\n");
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let binding = files.find(|&file| database.path(file).ends_with("sdl.ni")).expect("the program imports it");
    let mut waiting: Vec<&str> = Vec::new();
    let mut records: Vec<CRecord> = Vec::new();
    for declaration in database.declarations(binding) {
        match supported(|| record_read(database, declaration)) {
            Ok(record) => records.extend(record),
            Err(_) => waiting.push(declaration_name(database, declaration)),
        }
    }
    let mut assertions = String::new();
    let named: Vec<&str> = records.iter().map(|record| record.name.as_str()).chain(waiting.iter().copied()).collect();
    for record in records.iter().filter(|record| !is_anonymous(&record.name, &named)) {
        record.assertions_write(&mut assertions);
    }
    let asserted = assertions.matches("sizeof(SDL_").count();
    assert!(asserted >= 57, "the binding's records are asserted, not {asserted}");
    clang_agrees("sdl_layout", &assertions);
}

/// Every declaration of SDL's binding checks without an error, but for those that name an enum, P6's: the constants, the
/// types and the functions with every type that crosses to C, R-303.
#[test]
fn sdls_binding_checks_but_for_its_enums() {
    let mut program = program_load("scope main;\n\nconst sdl := scope \"sdl\";\n\nconst main := fn() { };\n");
    program.database.libraries_install(BTreeSet::from(["sdl".to_owned()]));
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let binding = files.find(|&file| database.path(file).ends_with("sdl.ni")).expect("the program imports it");
    let mut waiting: Vec<&str> = Vec::new();
    let mut checked = 0;
    for declaration in database.declarations(binding) {
        let name = declaration_name(database, declaration);
        let Ok(signature) = supported(|| database.declaration_signature(declaration)) else {
            waiting.push(name);
            continue;
        };
        let messages: Vec<&str> = signature.diagnostics.iter().map(|error| error.message.as_str()).collect();
        assert_eq!(messages, Vec::<&str>::new(), "{name}");
        checked += 1;
    }
    assert!(checked >= DECLARATIONS_WITHOUT_ENUM, "only {checked} check, and these wait: {waiting:?}");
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
    let offset_of = |index: usize| match &layout.kind {
        LayoutKind::Struct { offsets } => offsets[index],
        LayoutKind::Overlaid => 0,
        other => panic!("a record has no layout: {other:?}"),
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
