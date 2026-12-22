//! The diagnostic renderer's three forms over a line index, R-140, R-336.

use frontend::diagnostic::{
    Applicability, Code, Diagnostic, FileId, LineIndex, Position, SourceView, Span, render_human, render_json,
    render_short,
};

const SOURCE: &[u8] = b"//! doc\nconst x := 1;\n";
const PATH: &str = "tests/diagnostics/N0001.nl";

fn missing_scope_line() -> Diagnostic {
    Diagnostic::error(Code::MissingScopeLine, "missing scope line")
        .with_primary(Span::new(FileId(0), 8, 13), "`scope N0001;` comes before this")
        .with_help("insert the scope line")
        .with_edit(Applicability::Certain, Span::new(FileId(0), 8, 8), "scope N0001;\n\n")
}

#[test]
fn render_forms_agree_on_location() {
    let lines = LineIndex::new(SOURCE);
    let files = [SourceView { path: PATH, source: SOURCE, lines: &lines }];
    let diagnostic = missing_scope_line();
    let human = render_human(&diagnostic, &files);
    assert!(human.starts_with("error[N0001]: missing scope line\n --> tests/diagnostics/N0001.nl:2:1\n"), "{human}");
    assert!(human.contains("2 + scope N0001;\n"), "{human}");
    let short = render_short(&diagnostic, &files);
    assert_eq!(short, "tests/diagnostics/N0001.nl:2:1: error[N0001]: missing scope line\n");
    let event: serde_json::Value = serde_json::from_str(&render_json(&diagnostic, &files)).expect("one JSON line");
    assert_eq!(event["spans"][0]["line"].as_u64(), Some(2));
    assert_eq!(event["spans"][0]["file"].as_str(), Some(PATH));
}

#[test]
fn line_index_columns_count_bytes_from_one() {
    let lines = LineIndex::new("é\nx".as_bytes());
    assert_eq!(lines.position(2), Position { line: 1, column: 3 });
    assert_eq!(lines.position(3), Position { line: 2, column: 1 });
}
