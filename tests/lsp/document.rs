//! `crates/lsp/src/document.rs` held to the scripted client's own count of positions, `fuzz::session`.

use std::path::Path;

use fuzz::session;
use harness::sim::{Random, Seed};
use lsp::document::{Document, Encoding, Lines, path_uri};
use serde_json::{from_value, json};

const PIECES: &[&str] = &["a", "ä", "€", "𝄞", "\n", "\r\n", "\r", " := ", ";"];
const SEEDS: u64 = 500;
const PIECES_MAX: u64 = 12;

fn text_random(random: &mut Random) -> String {
    let count = random.below(PIECES_MAX);
    (0..count).map(|_| PIECES[random.below(PIECES.len() as u64) as usize]).collect()
}

#[test]
fn positions_equal_the_clients_and_give_their_offsets_back() {
    for seed in 0..SEEDS {
        let text = text_random(&mut Random::from_seed(Seed(seed)));
        let lines = Lines::new(text.as_bytes());
        let inside_line_end = |at: usize| text[..at].ends_with('\r') && text[at..].starts_with('\n');
        for at in (0..=text.len()).filter(|&at| text.is_char_boundary(at) && !inside_line_end(at)) {
            let position = lines.position(text.as_bytes(), at as u32, Encoding::Utf16);
            assert_eq!(json!(position), session::position(&text, at), "seed {seed}, byte {at} of {text:?}");
            assert_eq!(lines.offset(text.as_bytes(), position, Encoding::Utf16), at as u32, "seed {seed}: {text:?}");
        }
    }
}

#[test]
fn a_ranged_change_gives_the_text_after_it() {
    for seed in 0..SEEDS {
        let mut random = Random::from_seed(Seed(seed));
        let (before, after) = (text_random(&mut random), text_random(&mut random));
        let uri = path_uri(Path::new("/project/main.nl")).expect("a path is a URI");
        let mut document = Document::new(uri, 1, before.clone());
        let change = from_value(session::change_between(&before, &after)).expect("the client's change parses");
        document.change(2, vec![change], Encoding::Utf16);
        assert_eq!(document.text.as_slice(), after.as_bytes(), "seed {seed}: {before:?} to {after:?}");
    }
}
