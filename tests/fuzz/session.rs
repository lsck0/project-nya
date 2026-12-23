use fuzz::session::{change_between, edits_apply, position};
use serde_json::json;

/// The change between two texts, applied as the edit it is.
fn changed(before: &str, after: &str) -> String {
    let change = change_between(before, after);
    edits_apply(before, &json!([{ "range": change["range"], "newText": change["text"] }]))
}

#[test]
fn change_between_two_texts_gives_the_second() {
    let texts = ["", "a", "ab", "aab", "ä", "ö", "𝄞", "𝄟", "a\r\nb", "a\rb", "a\nb", "a\r\n\nb", "scope main;\n"];
    for before in texts {
        for after in texts {
            assert_eq!(changed(before, after), after, "from {before:?}");
        }
    }
}

#[test]
fn positions_count_utf16_and_every_line_end_once() {
    let text = "ä𝄞\r\nb\rc\nd";
    let places = [(0, 0, 0), (2, 0, 1), (6, 0, 3), (8, 1, 0), (10, 2, 0), (12, 3, 0), (13, 3, 1)];
    for (at, line, character) in places {
        assert_eq!(position(text, at), json!({ "line": line, "character": character }), "byte {at}");
    }
}

#[test]
fn edits_apply_from_their_places_in_the_text_before() {
    let edit = |start, end, text| {
        let at = |character: u32| json!({ "line": 0, "character": character });
        json!({ "range": { "start": at(start), "end": at(end) }, "newText": text })
    };
    assert_eq!(edits_apply("a𝄞c", &json!([edit(0, 1, "bb"), edit(3, 4, "")])), "bb𝄞");
}
