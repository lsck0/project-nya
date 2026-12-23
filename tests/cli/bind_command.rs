//! `nya bind` through `cli::run`: the files it leaves under `vendor/`, how it reports and what it exits with, R-227,
//! R-304, R-336.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::Code;
use fuzz::generate_header::platform_with_clang_headers;
use harness::sim::{Platform, SimulatedConsole};

/// Runs `nya bind <header>` and gives its exit code with what it wrote to standard error and to standard output.
fn bind(platform: &Platform, header: &str, format: &str) -> (u8, String, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let code = cli::run(&["bind", header, "-format", format].map(str::to_owned), &platform);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the output is UTF-8");
    (code, text(console.error()), text(console.output()))
}

fn write(platform: &Platform, path: &str, text: &str) {
    platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
}

#[test]
fn bind_leaves_what_the_header_gives_now() {
    let platform = platform_with_clang_headers();
    write(&platform, "/project/Limits.h", "#define LIMIT 4\nstatic inline int limit(void) { return LIMIT; }\n");
    // Left by a bind of an earlier header, whose targets differed.
    write(&platform, "/project/vendor/limits.x86_64-windows.ni", "scope limits;\n");
    write(&platform, "/project/vendor/other.ni", "scope other;\n");
    let left = |name: &str| platform.files.exists(&Path::new("/project/vendor").join(name));

    assert_eq!(bind(&platform, "Limits.h", "human").0, 0);
    assert!(left("limits.ni") && left("limits.inline.c") && left("other.ni") && !left("limits.x86_64-windows.ni"));
    write(&platform, "/project/Limits.h", "#define LIMIT 5\n");
    assert_eq!(bind(&platform, "Limits.h", "human").0, 0);
    let text = platform.files.read(Path::new("/project/vendor/limits.ni")).expect("the interface reads");
    assert!(String::from_utf8_lossy(&text).contains("LIMIT: c_int = 5;"), "the second bind replaces the first");
    assert!(!left("limits.inline.c"), "a header without inline functions has no C of them");
}

#[test]
fn bind_reports_on_the_stream_of_its_form_and_writes_nothing_on_an_error() {
    let platform = platform_with_clang_headers();
    write(&platform, "/project/broken.h", "missing broken(void);\n");
    let (code, error, output) = bind(&platform, "broken.h", "json");
    assert_eq!((code, error.as_str()), (1, ""), "{output}");
    let events: Vec<serde_json::Value> =
        output.lines().map(|line| serde_json::from_str(line).expect("each line is JSON")).collect();
    assert_eq!(events[0]["code"], Code::HeaderInvalid.to_string());
    assert_eq!(events.last().expect("a summary ends the run")["counts"]["errors"], 1);
    assert!(!platform.files.exists(Path::new("/project/vendor/broken.ni")));

    let (code, error, _) = bind(&platform, "absent.h", "human");
    assert_eq!((code, error.as_str()), (2, "nya bind: `absent.h` is no C header\n"));
}

/// The codes only `nya bind` gives have a header as their golden, `<code>.h`, R-145, rendered as `nya check` renders the
/// others; `NYA_BLESS=1` writes each `.expected`.
#[test]
fn r145_the_codes_of_a_header_render_their_goldens() {
    let real = Platform::real();
    let bless = real.environment.variable("NYA_BLESS").is_some_and(|value| value == "1");
    for code in [Code::DeclarationUnbound, Code::HeaderInvalid] {
        let path = format!("tests/diagnostics/{code}.h");
        let source = real.files.read(Path::new(&path)).expect("the golden reads");
        let platform = platform_with_clang_headers();
        write(&platform, &path, &String::from_utf8_lossy(&source));
        let (_, error, output) = bind(&platform, &path, "human");
        let rendered = error + &output;
        let expected = Path::new(&path).with_extension("expected");
        if bless {
            real.files.write(&expected, rendered.as_bytes()).expect("the expected output writes");
        }
        let expected = real.files.read(&expected).unwrap_or_default();
        assert_eq!(rendered, String::from_utf8_lossy(&expected), "{path}");
        assert_eq!(rendered.matches(&format!("[{code}]: ")).count(), 1, "one mistake, one code");
    }
}
