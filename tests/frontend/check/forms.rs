//! Where a form of a later phase stands that refuses a program.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{SOURCE_PATH, platform_with_std};

/// A form of a later phase is refused with its text and its place, whatever holds it, COMPILER_SPEC, Failure modes: a
/// type, a value that the rest of the body is checked without, a declaration, an instance of a generic function.
#[test]
fn a_form_of_a_later_phase_is_refused_with_its_text_and_its_place() {
    for (source, form, place) in [
        ("const f := fn(values: u8[]) {};\n", "`u8[]`", "3:23"),
        ("const Kind := union u8 { first; };\n", "`union u8 { first; }`", "3:15"),
        (
            "const Shape := union { circle: u8; point; };\nconst f := fn() {\n    let sum := 1 + 1;\n    let s := Shape.circle(1);\n};\n",
            "`Shape.circle(1)`",
            "6:14",
        ),
        (
            "const same := fn(left: $T, right: T) -> b8 {\n    return left == right;\n};\n\
             const P := struct { x: u8; };\nconst f := fn(p: P) {\n    same(p, p);\n};\n",
            "`left == right`",
            "4:12",
        ),
    ] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
        platform.files.write(Path::new(SOURCE_PATH), format!("scope main;\n\n{source}").as_bytes()).expect("written");
        let code = cli::run(&["check", SOURCE_PATH].map(str::to_owned), &platform);
        let errors = String::from_utf8_lossy(&console.error()).into_owned();
        let named = format!(", {form} at {SOURCE_PATH}:{place}\n");
        assert_eq!(code, 2, "{errors}{source}");
        assert!(errors.ends_with(&named), "{errors}{source}");
    }
}
