//! What the server says about one place of an open document, R-005: `frontend::query`'s answers, which `nya query`
//! gives too, R-351, in the protocol's shapes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use frontend::database::{Database, SourceFile};
use frontend::rename::Replacement;
use frontend::{editor, query};
use lsp_types::{
    Hover, HoverContents, Location, MarkupContent, MarkupKind, Position, Range, SemanticToken, SemanticTokenType,
    SemanticTokens, SemanticTokensLegend, TextEdit, Uri,
};
use serde_json::{Map, Value, json};

use crate::document::{Encoding, Lines, path_uri};

/// How a client reads places: the open documents as it names them, and its encoding.
pub struct Places {
    pub open: BTreeMap<PathBuf, OpenDocument>,
    pub encoding: Encoding,
}

/// An open document's URI as the client spells it, and the version of its text.
pub struct OpenDocument {
    pub uri: Uri,
    pub version: i32,
}

const _: () = assert!(size_of::<OpenDocument>() == 80);

impl Places {
    /// The URI of the file at `path`; `None` for a path that no URI holds.
    fn uri(&self, path: &Path) -> Option<Uri> {
        self.open.get(path).map(|document| document.uri.clone()).or_else(|| path_uri(path))
    }

    /// Each place by its file's URI; one file's places stand together, so its lines are counted once.
    pub fn locations(&self, database: &Database, found: &[query::Location]) -> Vec<Location> {
        let mut shown = Vec::with_capacity(found.len());
        for places in found.chunk_by(|left, right| left.file == right.file) {
            let file = places[0].file;
            let path = database.path(file);
            let Some(uri) = self.uri(path) else { continue };
            let text = database.text(file).bytes();
            let lines = Lines::new(text);
            let ranges = places.iter().map(|place| lines.range(text, [place.start, place.end], self.encoding));
            shown.extend(ranges.map(|range| Location::new(uri.clone(), range)));
        }
        shown
    }
}

/// The byte offset of a client's position in a file of the program.
pub fn offset(database: &Database, file: SourceFile, position: Position, encoding: Encoding) -> u32 {
    let text = database.text(file).bytes();
    Lines::new(text).offset(text, position, encoding)
}

/// What stands at a place, R-439: the declaration as written, its text and what is known of it.
pub fn hover(database: &Database, file: SourceFile, offset: u32, encoding: Encoding, markdown: bool) -> Option<Hover> {
    let described = editor::describe(database, file, offset)?;
    let code = if markdown { format!("```nya\n{}\n```", described.code) } else { described.code };
    let paragraphs = [code, described.documentation, described.facts.join(", ")];
    let value = paragraphs.into_iter().filter(|paragraph| !paragraph.is_empty()).collect::<Vec<String>>().join("\n\n");
    let kind = if markdown { MarkupKind::Markdown } else { MarkupKind::PlainText };
    let text = database.text(file).bytes();
    let range = Lines::new(text).range(text, [described.location.start, described.location.end], encoding);
    Some(Hover { contents: HoverContents::Markup(MarkupContent { kind, value }), range: Some(range) })
}

/// Where the name at a place is declared.
pub fn definition(database: &Database, file: SourceFile, offset: u32, places: &Places) -> Option<Location> {
    let named = query::target_at(database, file, offset)?;
    let declared = query::definition(database, named.target)?;
    places.locations(database, &[declared]).pop()
}

/// Every use in `database` of what the name at a place means, after its declaration when that is asked for; in error
/// why a use could be missing.
pub fn references(
    database: &Database,
    file: SourceFile,
    offset: u32,
    declaration: bool,
    places: &Places,
) -> Result<Option<Vec<Location>>, String> {
    let Some(named) = query::target_at(database, file, offset) else { return Ok(None) };
    let mut found = Vec::new();
    if declaration {
        found.extend(query::definition(database, named.target));
    }
    found.extend(query::references_or_form(database, named.target).map_err(|form| form.reason(database))?);
    Ok(Some(places.locations(database, &found)))
}

/// The range of a location in its file.
pub fn location_range(database: &Database, location: query::Location, encoding: Encoding) -> Range {
    let text = database.text(location.file).bytes();
    Lines::new(text).range(text, [location.start, location.end], encoding)
}

/// The edits of one file, and the version of the text they are for when it is open.
pub struct FileEdits {
    uri: Uri,
    version: Option<i32>,
    edits: Vec<TextEdit>,
}

const _: () = assert!(size_of::<FileEdits>() == 104);

/// The edits that write a rename's replacements in every file of `database`, by path.
pub fn rename_edits(
    database: &Database,
    mut found: Vec<Replacement>,
    places: &Places,
) -> Result<Vec<FileEdits>, String> {
    // The declaration comes first, wherever its file's other places are.
    found.sort_by_key(|replacement| (database.path(replacement.location.file), replacement.location.start));
    let mut files = Vec::new();
    for of_file in found.chunk_by(|left, right| left.location.file == right.location.file) {
        let file = of_file[0].location.file;
        let path = database.path(file);
        let Some(uri) = places.uri(path) else {
            return Err(format!("`{}` holds a use and has no URI", path.display()));
        };
        let text = database.text(file).bytes();
        let lines = Lines::new(text);
        let edits = of_file.iter().map(|Replacement { location, text: written }| {
            TextEdit::new(lines.range(text, [location.start, location.end], places.encoding), written.clone())
        });
        let edits = edits.collect();
        files.push(FileEdits { uri, version: places.open.get(path).map(|document| document.version), edits });
    }
    Ok(files)
}

/// The `WorkspaceEdit` of `files`, for a client that takes `documentChanges` with the version each open document has
/// to have still, so that it refuses an edit of an older text itself.
pub fn workspace_edit(files: Vec<FileEdits>, is_versioned: bool) -> Value {
    if is_versioned {
        let changes = files.into_iter().map(|FileEdits { uri, version, edits }| {
            json!({ "textDocument": { "uri": uri, "version": version }, "edits": edits })
        });
        return json!({ "documentChanges": changes.collect::<Vec<Value>>() });
    }
    let changes = files.into_iter().map(|file| (file.uri.as_str().to_owned(), json!(file.edits)));
    json!({ "changes": changes.collect::<Map<String, Value>>() })
}

/// The one kind of token the server marks, since the grammar knows the others, R-007.
pub fn semantic_legend() -> SemanticTokensLegend {
    SemanticTokensLegend { token_types: vec![SemanticTokenType::OPERATOR], token_modifiers: Vec::new() }
}

/// The user operators at a location, each placed from the one before it as the protocol has it.
pub fn semantic_tokens(database: &Database, within: query::Location, encoding: Encoding) -> SemanticTokens {
    let text = database.text(within.file).bytes();
    let lines = Lines::new(text);
    let mut data = Vec::new();
    let mut before = Position::default();
    for operator in editor::user_operators(database, within.file, [within.start, within.end]) {
        let place = lines.range(text, operator, encoding);
        let is_same_line = place.start.line == before.line;
        data.push(SemanticToken {
            delta_line: place.start.line - before.line,
            delta_start: place.start.character - if is_same_line { before.character } else { 0 },
            length: place.end.character - place.start.character,
            token_type: 0,
            token_modifiers_bitset: 0,
        });
        before = place.start;
    }
    SemanticTokens { result_id: None, data }
}
