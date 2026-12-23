//! Scalar intrinsics: the values they compute and the sites their checks trap at.

use backend::ir::module_verify;
use backend::lower::module_sites_place;
use frontend::diagnostic::LineIndex;

use super::{database_with, module_run, program_module, root_function};

#[test]
fn integer_arithmetic_lowers_to_the_exit_code_it_computes() {
    let source = b"scope main;\n\n@c_import(.{ library = \"c\" })\nconst exit: fn(status: s32) -> noreturn;\n\n\
        const twice := fn(value: u8) -> u8 {\n    return value + value;\n};\n\n\
        const main := fn() {\n    exit(s32.(twice(21)));\n};\n";
    let module = program_module(&database_with(source), "lower_exit");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

#[test]
fn a_trap_site_is_its_operator_offset_in_the_copy_until_the_driver_places_it() {
    let source = "scope main;\n\nconst f := fn(value: u32) -> u64 {\n    return u64.(value + 1) * 2;\n};\n";
    let database = database_with(source.as_bytes());
    let mut module = program_module(&database, "lower_sites");
    let hash = root_function(&module, "f").hash(&module.symbols);
    let start = source.find("const f").expect("f is declared") as u32;
    let lines = LineIndex::new(source.as_bytes());
    module_sites_place(&mut module, "main.nl", |_, offset| {
        let position = lines.position(start + offset);
        (position.line, position.column)
    });
    assert_eq!(module_verify(&module), Ok(()));
    let function = root_function(&module, "f");
    let sites: Vec<(u32, u32)> = function.sites.iter().map(|site| (site.line, site.column)).collect();
    assert_eq!(sites, [(4, 23), (4, 15), (4, 28)], "`+`, the conversion's `.(` and `*`, in the order they run");
    assert_eq!(function.path.map(|path| module.symbols.text(path)).as_deref(), Some("main.nl"));
    assert_eq!(function.hash(&module.symbols), hash, "a site's line is no part of the hash, R-017");
}
