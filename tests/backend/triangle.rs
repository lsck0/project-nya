//! `examples/triangle/main.nl`: its two shaders draw the triangle on a device without a window, and what it declares of
//! SDL is what SDL's headers say. `tests/shipped/` builds and runs the program itself.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use frontend::check::{SignatureKind, Type};
use frontend::database::{declaration_name, name_text};
use frontend::lang::Scalar;
use frontend::layout::LayoutKind;
use frontend::loader::Loaded;
use harness::sim::{Platform, ProcessCommand};

use crate::BUILD_DIRECTORY;
use crate::codegen_spirv::body::{draw_run, readers_take};
use crate::lower::shader::{declaration_lower, program_load};

const EXAMPLE_PATH: &str = "examples/triangle/main.nl";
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
    let platform = Platform::real();
    let program = example_load();
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let root = files.find(|&file| database.path(file).ends_with("main.nl")).expect("the program has its root file");
    let mut assertions = "#include <SDL3/SDL.h>\n#include <stddef.h>\n".to_owned();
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
    let path = Path::new(BUILD_DIRECTORY).join("triangle_layout.c");
    platform.files.write(&path, assertions.as_bytes()).expect("the C file writes");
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
