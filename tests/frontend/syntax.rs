//! The lexer through its public entry, R-122, R-262, R-106, and the missing scope line it reports, N0001.

use frontend::diagnostic::{Applicability, Code, FileId};
use frontend::syntax::{TokenIndex, TokenKind, Tokens, lex, scope_line_missing};

const HELLO: &[u8] =
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n";

fn significant_texts(tokens: &Tokens, source: &[u8]) -> Vec<String> {
    tokens
        .items(source)
        .filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof)
        .map(|item| String::from_utf8_lossy(item.text).into_owned())
        .collect()
}

#[test]
fn lex_hello_gives_its_tokens_and_eof() {
    let tokens = lex(HELLO);
    assert_eq!(tokens.kinds.len(), tokens.starts.len());
    assert_eq!(tokens.kinds.last(), Some(&TokenKind::Eof));
    assert_eq!(tokens.starts.last().copied(), Some(HELLO.len() as u32));
    let texts = significant_texts(&tokens, HELLO);
    assert_eq!(&texts[..3], ["scope", "main", ";"]);
    assert!(texts.contains(&"\"hello, world\"".to_owned()), "the string is one token: {texts:?}");
    assert!(!tokens.kinds.iter().any(|kind| kind.is_error()));
}

#[test]
fn lex_keeps_trivia_so_texts_give_source() {
    let source = b"//! file\n/// item\nconst x := 1; // end\n";
    let tokens = lex(source);
    let joined: Vec<u8> = tokens.items(source).flat_map(|item| item.text.to_vec()).collect();
    assert_eq!(joined, source);
    let comments: Vec<TokenKind> = tokens.kinds.iter().copied().filter(|kind| kind.is_trivia()).collect();
    assert!(comments.contains(&TokenKind::FileComment) && comments.contains(&TokenKind::DocComment));
    assert!(comments.contains(&TokenKind::Comment));
}

#[test]
fn lex_numbers_as_one_wide_token_by_r262() {
    let source = b"0x1.8p3 2.5e-3 1_000 12km 0..5 pair.1.2";
    let tokens = lex(source);
    let texts = significant_texts(&tokens, source);
    assert_eq!(texts, ["0x1.8p3", "2.5e-3", "1_000", "12km", "0", "..", "5", "pair", ".", "1", ".", "2"]);
}

#[test]
fn lex_hex_member_call_hex_float_and_member_digit_by_r262() {
    let cases: &[(&[u8], &[&str])] = &[
        (b"0xFF.abs()", &["0xFF", ".", "abs", "(", ")"]),
        (b"0x1.FFFFFEp127", &["0x1.FFFFFEp127"]),
        (b"0x1p-126", &["0x1p-126"]),
        (b"x.0", &["x", ".", "0"]),
    ];
    for (source, expected) in cases {
        assert_eq!(significant_texts(&lex(source), source), *expected, "{}", String::from_utf8_lossy(source));
    }
}

#[test]
fn lex_invalid_bytes_as_error_tokens_without_panic() {
    let source = [0xFF, b'x', 0xC0, b'"', 0xFF, b'"'];
    let tokens = lex(&source);
    assert_eq!(tokens.kinds[0], TokenKind::InvalidUtf8);
    assert_eq!(tokens.kind(TokenIndex(3)), TokenKind::String, "invalid UTF-8 inside a string stays in it");
}

#[test]
fn scope_line_missing_reports_n0001_whose_fix_inserts_the_stem() {
    let source = b"//! doc\nconst x := 1;\n";
    let tokens = lex(source);
    let diagnostic = scope_line_missing(&tokens, source, FileId(0), "N0001").expect("the scope line is missing");
    assert_eq!(diagnostic.code, Code::MissingScopeLine);
    let edit = &diagnostic.edits[0];
    assert_eq!(
        (edit.applicability, edit.span.start, edit.text.as_str()),
        (Applicability::Certain, 8, "scope N0001;\n\n")
    );
    assert!(scope_line_missing(&lex(HELLO), HELLO, FileId(0), "main").is_none());
}
