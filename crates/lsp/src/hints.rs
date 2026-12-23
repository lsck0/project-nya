//! Inlay hints, R-437: `frontend::editor`'s hints in the protocol's shapes, and the client's setting for them.

use frontend::database::{Database, SourceFile};
use frontend::editor::{self, Hint, HintKinds, HintShown, ImportEdit};
use lsp_types::{InlayHint, InlayHintKind, InlayHintLabel, InlayHintLabelPart, Range, TextEdit};
use serde_json::Value;

use crate::answers::Places;
use crate::document::{Encoding, Lines};

/// The kinds a client asks for in `nya.hints` of its settings, each on until it is `false`.
pub fn kinds_of(settings: &Value) -> HintKinds {
    let hints = &settings["nya"]["hints"];
    let asked = |kind: &str| *hints != Value::Bool(false) && hints[kind] != Value::Bool(false);
    HintKinds { types: asked("types"), arguments: asked("arguments") }
}

/// The hints of a range of an open document.
pub fn hints(database: &Database, file: SourceFile, range: Range, kinds: HintKinds, places: &Places) -> Vec<InlayHint> {
    let text = database.text(file).bytes();
    let shown = Shown { database, places, text, lines: &Lines::new(text) };
    let bytes = shown.lines.bytes(text, range, places.encoding);
    editor::hints(database, file, bytes, kinds).into_iter().map(|hint| shown.hint(hint)).collect()
}

/// The document whose hints are shown.
struct Shown<'shown> {
    database: &'shown Database,
    places: &'shown Places,
    text: &'shown [u8],
    lines: &'shown Lines,
}

impl Shown<'_> {
    fn hint(&self, hint: Hint) -> InlayHint {
        let position = self.lines.position(self.text, hint.at, self.places.encoding);
        match hint.shown {
            HintShown::Type { text, declared, edit } => {
                let location = declared.and_then(|declared| self.places.locations(self.database, &[declared]).pop());
                let name = InlayHintLabelPart { value: text, location, ..InlayHintLabelPart::default() };
                let colon = InlayHintLabelPart { value: ": ".to_owned(), ..InlayHintLabelPart::default() };
                let edits = edit.map(|edit| {
                    let mut edits = import_edits(self.lines, self.text, &edit.imports, self.places.encoding);
                    let range = self.lines.range(self.text, edit.replaced, self.places.encoding);
                    edits.push(TextEdit::new(range, edit.text));
                    edits
                });
                InlayHint {
                    text_edits: edits,
                    ..plain(position, InlayHintLabel::LabelParts(vec![colon, name]), InlayHintKind::TYPE)
                }
            }
            HintShown::Argument(parameter) => InlayHint {
                padding_right: Some(true),
                ..plain(position, InlayHintLabel::String(format!("{parameter}:")), InlayHintKind::PARAMETER)
            },
        }
    }
}

fn plain(position: lsp_types::Position, label: InlayHintLabel, kind: InlayHintKind) -> InlayHint {
    InlayHint {
        position,
        label,
        kind: Some(kind),
        text_edits: None,
        tooltip: None,
        padding_left: None,
        padding_right: None,
        data: None,
    }
}

/// The edits that insert `imports` into a document.
pub fn import_edits(lines: &Lines, text: &[u8], imports: &[ImportEdit], encoding: Encoding) -> Vec<TextEdit> {
    let edit =
        |import: &ImportEdit| TextEdit::new(lines.range(text, [import.at, import.at], encoding), import.text.clone());
    imports.iter().map(edit).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_kind_is_on_until_its_setting_is_false() {
        let both = HintKinds { types: true, arguments: true };
        for settings in [json!(null), json!({}), json!({ "nya": {} }), json!({ "nya": { "hints": true } })] {
            assert_eq!(kinds_of(&settings), both, "{settings}");
        }
        assert_eq!(kinds_of(&json!({ "nya": { "hints": { "types": false } } })), HintKinds { types: false, ..both });
        let arguments_off = json!({ "nya": { "hints": { "arguments": false } } });
        assert_eq!(kinds_of(&arguments_off), HintKinds { arguments: false, ..both });
        let off = HintKinds { types: false, arguments: false };
        assert_eq!(kinds_of(&json!({ "nya": { "hints": false } })), off);
    }
}
