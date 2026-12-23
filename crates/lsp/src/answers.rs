//! What the server says about one place of an open document, R-005: `frontend::query`'s answers, which `nya query`
//! gives too, R-351, in the protocol's shapes.

use std::collections::BTreeMap;
use std::path::PathBuf;

use frontend::database::{Database, SourceFile};
use frontend::{editor, query};
use lsp_types::{Hover, HoverContents, Location, MarkupContent, MarkupKind, Position, Uri};

use crate::document::{Encoding, Lines, path_uri};

/// How a client reads places: the open documents' URIs as it spells them, and its encoding.
pub struct Places {
    pub uris: BTreeMap<PathBuf, Uri>,
    pub encoding: Encoding,
}

impl Places {
    /// Each place by its file's URI; one file's places stand together, so its lines are counted once.
    pub fn locations(&self, database: &Database, found: &[query::Location]) -> Vec<Location> {
        let mut shown = Vec::with_capacity(found.len());
        for places in found.chunk_by(|left, right| left.file == right.file) {
            let file = places[0].file;
            let path = database.path(file);
            let Some(uri) = self.uris.get(path).cloned().or_else(|| path_uri(path)) else { continue };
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

/// Every use in `database` of what the name at a place means, after its declaration when that is asked for.
pub fn references(
    database: &Database,
    file: SourceFile,
    offset: u32,
    declaration: bool,
    places: &Places,
) -> Option<Vec<Location>> {
    let named = query::target_at(database, file, offset)?;
    let mut found = Vec::new();
    if declaration {
        found.extend(query::definition(database, named.target));
    }
    found.extend(query::references(database, named.target));
    Some(places.locations(database, &found))
}
