//! An open document as the client edits it: its text in bytes, the line index of the protocol, which ends a line at
//! `\n`, `\r\n` and `\r`, the conversion between a byte offset and a position in the encoding negotiated with the
//! client, file URIs, and the overlay `FileSystem` through which a load reads an open document's text in place of the
//! file on disk.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;
use std::sync::Arc;

use harness::sim::{DirectoryEntry, EntryKind, FileSystem, Watch};
use lsp_types::{Position, PositionEncodingKind, Range, TextDocumentContentChangeEvent, Uri};

// -------------------------------------------------------------------------------------------------------- positions

/// The unit of a position's `character`, negotiated at `initialize`.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf16,
}

impl Encoding {
    /// UTF-8 when the client offers it, since the compiler counts bytes; else UTF-16, which every client speaks.
    pub fn negotiate(offered: Option<&[PositionEncodingKind]>) -> Self {
        match offered {
            Some(kinds) if kinds.contains(&PositionEncodingKind::UTF8) => Self::Utf8,
            _ => Self::Utf16,
        }
    }

    pub fn kind(self) -> PositionEncodingKind {
        match self {
            Self::Utf8 => PositionEncodingKind::UTF8,
            Self::Utf16 => PositionEncodingKind::UTF16,
        }
    }

    fn units(self, character: char) -> u32 {
        let units = match self {
            Self::Utf8 => character.len_utf8(),
            Self::Utf16 => character.len_utf16(),
        };
        units as u32
    }
}

/// How many bytes of a line lie between two marks, or up to three more where a character stands across the last.
const MARK_BYTES: u32 = 256;

/// Where each line starts and, in a line longer than `MARK_BYTES`, marks to count from: a report asks for the position
/// of each mistake on a line, and counting each from the line's start would cost the square of its length.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Lines {
    /// The byte each line starts at, the first line's 0 included.
    starts: Vec<u32>,
    marks: Vec<Mark>,
}

/// A place between two characters of a line and the UTF-16 units before it there. In UTF-8 those units are its bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Mark {
    byte: u32,
    utf16: u32,
}
const _: () = assert!(size_of::<Mark>() == 8);

/// The bytes of a line between two of its marks, or its ends, and the units of the line before them.
struct Stretch {
    bytes: std::ops::Range<u32>,
    units: u32,
}

impl Lines {
    pub fn new(text: &[u8]) -> Self {
        let mut starts = vec![0];
        for (index, &byte) in text.iter().enumerate() {
            if byte == b'\n' || (byte == b'\r' && text.get(index + 1) != Some(&b'\n')) {
                starts.push(offset(index + 1));
            }
        }
        let mut marks = Vec::new();
        for (index, &start) in starts.iter().enumerate() {
            let next = starts.get(index + 1).copied().unwrap_or(offset(text.len()));
            if next - start > MARK_BYTES {
                line_marks_add(text, start..next, &mut marks);
            }
        }
        Self { starts, marks }
    }

    /// The last stretch of the bytes `line`, which start a line, whose first place is not past what is looked for.
    fn stretch(&self, line: std::ops::Range<u32>, encoding: Encoding, is_past: impl Fn(&Stretch) -> bool) -> Stretch {
        let first = self.marks.partition_point(|mark| mark.byte <= line.start);
        let after = self.marks.partition_point(|mark| mark.byte < line.end);
        let marks = &self.marks[first..after];
        let from = |index: usize| {
            let end = marks.get(index + 1).map_or(line.end, |mark| mark.byte);
            let units = match encoding {
                Encoding::Utf8 => marks[index].byte - line.start,
                Encoding::Utf16 => marks[index].utf16,
            };
            Stretch { bytes: marks[index].byte..end, units }
        };
        let (mut low, mut high) = (0, marks.len());
        while low < high {
            let middle = low.midpoint(high);
            if is_past(&from(middle)) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        match low.checked_sub(1) {
            Some(index) => from(index),
            None => Stretch { bytes: line.start..marks.first().map_or(line.end, |mark| mark.byte), units: 0 },
        }
    }

    /// The bytes of `line` without its end, empty at the text's end for a line past the last.
    pub fn content(&self, text: &[u8], line: u32) -> std::ops::Range<u32> {
        let length = offset(text.len());
        let Some(&start) = self.starts.get(line as usize) else { return length..length };
        let mut end = self.starts.get(line as usize + 1).copied().unwrap_or(length);
        while end > start && matches!(text[end as usize - 1], b'\n' | b'\r') {
            end -= 1;
        }
        start..end
    }

    /// The position of a byte offset; one inside a character is that character's start. A byte that is no UTF-8, which
    /// only a file on disk holds, counts as one unit.
    pub fn position(&self, text: &[u8], at: u32, encoding: Encoding) -> Position {
        let at = at.min(offset(text.len()));
        let line = self.starts.partition_point(|&start| start <= at).saturating_sub(1);
        let next = self.starts.get(line + 1).copied().unwrap_or(offset(text.len()));
        let stretch = self.stretch(self.starts[line]..next, encoding, |stretch| stretch.bytes.start > at);
        let mut units = stretch.units;
        let mut byte = stretch.bytes.start;
        for chunk in text[byte as usize..stretch.bytes.end as usize].utf8_chunks() {
            for character in chunk.valid().chars() {
                byte += character.len_utf8() as u32;
                if byte > at {
                    return Position::new(line as u32, units);
                }
                units += encoding.units(character);
            }
            let taken = chunk.invalid().len().min((at - byte) as usize);
            units += taken as u32;
            byte += taken as u32;
            if byte >= at {
                break;
            }
        }
        Position::new(line as u32, units)
    }

    /// The byte offset of a position: one past its line's end is the line's end, one inside a character its start.
    pub fn offset(&self, text: &[u8], position: Position, encoding: Encoding) -> u32 {
        let content = self.content(text, position.line);
        let stretch = self.stretch(content, encoding, |stretch| stretch.units > position.character);
        let mut left = position.character - stretch.units;
        let mut byte = stretch.bytes.start;
        for chunk in text[byte as usize..stretch.bytes.end as usize].utf8_chunks() {
            for character in chunk.valid().chars() {
                let units = encoding.units(character);
                if units > left {
                    return byte;
                }
                left -= units;
                byte += character.len_utf8() as u32;
            }
            let taken = offset(chunk.invalid().len()).min(left);
            left -= taken;
            byte += taken;
        }
        byte
    }

    pub fn range(&self, text: &[u8], bytes: [u32; 2], encoding: Encoding) -> Range {
        Range::new(self.position(text, bytes[0], encoding), self.position(text, bytes[1], encoding))
    }

    /// The bytes of a client's range; an end before its start is its start.
    pub fn bytes(&self, text: &[u8], range: Range, encoding: Encoding) -> [u32; 2] {
        let start = self.offset(text, range.start, encoding);
        [start, self.offset(text, range.end, encoding).max(start)]
    }
}

/// Adds a mark at the first place between two characters after every `MARK_BYTES` bytes of a line, none at its end,
/// which is where the next line starts.
fn line_marks_add(text: &[u8], line: std::ops::Range<u32>, marks: &mut Vec<Mark>) {
    let mut place = Mark { byte: line.start, utf16: 0 };
    let mut due = line.start + MARK_BYTES;
    let mut step_over = |bytes: usize, units: u32| {
        place.byte += offset(bytes);
        place.utf16 += units;
        if place.byte >= due && place.byte < line.end {
            marks.push(place);
            due = place.byte + MARK_BYTES;
        }
    };
    for chunk in text[line.start as usize..line.end as usize].utf8_chunks() {
        for character in chunk.valid().chars() {
            step_over(character.len_utf8(), Encoding::Utf16.units(character));
        }
        if !chunk.invalid().is_empty() {
            step_over(chunk.invalid().len(), offset(chunk.invalid().len()));
        }
    }
}

/// A byte offset as every span holds it; the compiler reads no file past 4 GiB.
fn offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

// -------------------------------------------------------------------------------------------------------- documents

/// A document the client opened: its URI as the client spells it, its version and its text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Document {
    pub uri: Uri,
    pub version: i32,
    pub text: Arc<Vec<u8>>,
}

impl Document {
    pub fn new(uri: Uri, version: i32, text: String) -> Self {
        Self { uri, version, text: Arc::new(text.into_bytes()) }
    }

    /// Applies a `didChange`'s changes in order, each range in the text the change before it left.
    pub fn change(&mut self, version: i32, changes: Vec<TextDocumentContentChangeEvent>, encoding: Encoding) {
        self.version = version;
        for change in changes {
            match change.range {
                None => self.text = Arc::new(change.text.into_bytes()),
                Some(range) => {
                    let [start, end] = Lines::new(&self.text).bytes(&self.text, range, encoding);
                    Arc::make_mut(&mut self.text).splice(start as usize..end as usize, change.text.into_bytes());
                }
            }
        }
    }
}

/// The open documents by path.
pub type Documents = BTreeMap<PathBuf, Document>;

/// The files a load reads: an open document's text, else what `inner` holds.
pub struct Overlay {
    inner: Arc<dyn FileSystem>,
    texts: BTreeMap<PathBuf, Arc<Vec<u8>>>,
}

impl Overlay {
    pub fn new(inner: Arc<dyn FileSystem>, documents: &Documents) -> Self {
        let texts = documents.iter().map(|(path, document)| (path.clone(), document.text.clone())).collect();
        Self { inner, texts }
    }

    /// The entries of the directory at `path` that an open document is or lies under, sorted.
    fn entries_open(&self, path: &Path) -> BTreeSet<PathBuf> {
        let below = self.texts.keys().filter_map(|open| open.strip_prefix(path).ok());
        below.filter_map(|relative| relative.components().next()).map(|entry| path.join(entry)).collect()
    }
}

impl FileSystem for Overlay {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.texts.get(path) {
            Some(text) => Ok(text.as_ref().clone()),
            None => self.inner.read(path),
        }
    }

    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        match self.texts.get(path) {
            Some(text) => text.as_slice().clone_into(bytes),
            None => self.inner.read_into(path, bytes)?,
        }
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(self.entries(path)?.into_iter().map(|entry| entry.path).collect())
    }

    /// The entries on disk, and those that only documents not saved yet make.
    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let open = self.entries_open(path);
        let mut entries = match self.inner.entries(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound && !open.is_empty() => Vec::new(),
            Err(error) => return Err(error),
        };
        for path in open {
            let is_document = self.texts.contains_key(&path);
            match entries.binary_search_by(|entry| entry.path.cmp(&path)) {
                Ok(place) if is_document && entries[place].kind == EntryKind::Special => {
                    entries[place].kind = EntryKind::File;
                }
                Ok(_) => {}
                Err(place) => {
                    let kind = if is_document { EntryKind::File } else { EntryKind::Directory };
                    entries.insert(place, DirectoryEntry { path, kind });
                }
            }
        }
        Ok(entries)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let on_disk = self.inner.entry_kind(path);
        if self.texts.contains_key(path) && on_disk != Some(EntryKind::Symlink) {
            return Some(EntryKind::File);
        }
        on_disk.or_else(|| self.exists(path).then_some(EntryKind::Directory))
    }

    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path) || self.texts.keys().any(|open| open.starts_with(path))
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        let error = match self.inner.canonicalize(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && self.exists(path) => error,
            answer => return answer,
        };
        // A document not saved yet, or a directory that only such ones lie in, stands where its directory does.
        let Some(directory) = path.parent() else { return Err(error) };
        let Some(name) = path.file_name() else { return Err(error) };
        Ok(self.canonicalize(directory)?.join(name))
    }

    fn is_symlink(&self, path: &Path) -> bool {
        self.inner.is_symlink(path)
    }

    fn is_special(&self, path: &Path) -> bool {
        !self.texts.contains_key(path) && self.inner.is_special(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()> {
        self.inner.symlink(target, link)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn write_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_synced(path, bytes)
    }

    fn directory_sync(&self, directory: &Path) -> io::Result<()> {
        self.inner.directory_sync(directory)
    }

    fn mode(&self, path: &Path) -> io::Result<u32> {
        self.inner.mode(path)
    }

    fn watch(&self, directories: &[PathBuf], inotify_watches_max: Option<u32>) -> io::Result<Box<dyn Watch>> {
        self.inner.watch(directories, inotify_watches_max)
    }
}

// ------------------------------------------------------------------------------------------------------------- URIs

const FILE_SCHEME: &str = "file://";

/// The absolute path a `file` URI names, its authority empty or `localhost`; `None` for any other URI.
pub fn uri_path(uri: &Uri) -> Option<PathBuf> {
    let (scheme, rest) = uri.as_str().split_at_checked(FILE_SCHEME.len())?;
    if !scheme.eq_ignore_ascii_case(FILE_SCHEME) {
        return None;
    }
    let encoded = rest.strip_prefix("localhost").unwrap_or(rest);
    let encoded = encoded.split(['?', '#']).next().unwrap_or_default();
    if !encoded.starts_with('/') {
        return None;
    }
    let mut decoded = Vec::with_capacity(encoded.len());
    let mut bytes = encoded.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            decoded.push(byte);
            continue;
        }
        let digits = [bytes.next()?, bytes.next()?];
        decoded.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
    }
    String::from_utf8(decoded).ok().map(PathBuf::from)
}

/// The `file` URI of an absolute path, every byte outside RFC 3986's unreserved set and `/` percent encoded.
pub fn path_uri(path: &Path) -> Option<Uri> {
    let mut text = FILE_SCHEME.to_owned();
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            text.push(char::from(byte));
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    Uri::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use harness::sim::{Faults, Platform, Random, Seed};

    use super::*;

    const ENCODINGS: [Encoding; 2] = [Encoding::Utf8, Encoding::Utf16];

    fn change(range: Option<Range>, text: &str) -> TextDocumentContentChangeEvent {
        TextDocumentContentChangeEvent { range, range_length: None, text: text.to_owned() }
    }

    #[test]
    fn positions_count_the_units_of_their_encoding() {
        let text = "ä€𝄞x".as_bytes();
        let lines = Lines::new(text);
        let characters = |encoding| [0, 2, 5, 9, 10].map(|at| lines.position(text, at, encoding).character);
        assert_eq!(characters(Encoding::Utf8), [0, 2, 5, 9, 10]);
        assert_eq!(characters(Encoding::Utf16), [0, 1, 2, 4, 5]);
    }

    #[test]
    fn offsets_give_their_positions_back_at_every_character() {
        let text = "scope main;\r\nä€\r𝄞𝄞\n\nend";
        let lines = Lines::new(text.as_bytes());
        for encoding in ENCODINGS {
            for (at, character) in text.char_indices().filter(|(_, character)| !matches!(character, '\r' | '\n')) {
                let position = lines.position(text.as_bytes(), at as u32, encoding);
                assert_eq!(lines.offset(text.as_bytes(), position, encoding), at as u32, "{character:?} {encoding:?}");
            }
        }
        assert_eq!(lines.starts, [0, 13, 19, 28, 29]);
    }

    /// A line of `count` pieces: characters of one to four bytes and bytes that are no UTF-8, whole or cut short.
    fn long_line(random: &mut Random, count: usize) -> Vec<u8> {
        let pieces: [&[u8]; 8] =
            [b"a", "ä".as_bytes(), "€".as_bytes(), "𝄞".as_bytes(), b"\xff", b"\xe2\x82", b"\xf0\x9d\x84", b"\x80"];
        (0..count).flat_map(|_| pieces[random.below(pieces.len() as u64) as usize]).copied().collect()
    }

    /// The same text without its marks counts every place from its line's start.
    fn marks_change_nothing(text: &[u8]) {
        let lines = Lines::new(text);
        let unmarked = Lines { marks: Vec::new(), ..lines.clone() };
        let length = offset(text.len());
        let past_the_last = Position::new(offset(lines.starts.len()), 0);
        for encoding in ENCODINGS {
            for at in 0..=length + 1 {
                let position = unmarked.position(text, at, encoding);
                assert_eq!(lines.position(text, at, encoding), position, "byte {at} of {length} {encoding:?}");
                for place in [position, Position::new(position.line, at), past_the_last] {
                    let expected = unmarked.offset(text, place, encoding);
                    assert_eq!(lines.offset(text, place, encoding), expected, "{place:?} of {length} {encoding:?}");
                }
            }
        }
    }

    #[test]
    fn marks_change_no_position_and_no_offset() {
        let mut random = Random::from_seed(Seed(7));
        for (count, end) in [(200, "\n"), (600, "\r\n"), (900, ""), (300, "\r"), (257, "\n\n")] {
            let text = [&b"short\n"[..], &long_line(&mut random, count), end.as_bytes(), &long_line(&mut random, 400)];
            marks_change_nothing(&text.concat());
        }
    }

    /// A line may end where its next mark would stand, which is also where the next line starts.
    #[test]
    fn marks_change_nothing_where_a_line_ends_on_one() {
        for length in [255, 256, 257, 511, 512, 513, 768] {
            for end in ["", "\n", "\r\n"] {
                for after in ["", "\n", "next", "\nnext\n"] {
                    let line = "a".repeat(length - end.len());
                    marks_change_nothing([&line, end, after].concat().as_bytes());
                }
            }
        }
    }

    /// `position` and `offset` read one stretch for a place, so what a report reads grows with its mistakes and not with
    /// their square.
    #[test]
    fn a_place_on_a_long_line_is_counted_from_a_mark_beside_it() {
        let text = long_line(&mut Random::from_seed(Seed(3)), 8_000);
        let lines = Lines::new(&text);
        for at in 0..offset(text.len()) {
            for encoding in ENCODINGS {
                let line = 0..offset(text.len());
                let by_byte = lines.stretch(line.clone(), encoding, |stretch| stretch.bytes.start > at);
                let by_units = lines.stretch(line, encoding, |stretch| stretch.units > at);
                for stretch in [by_byte, by_units] {
                    assert!(stretch.bytes.len() < MARK_BYTES as usize + 4, "{at}: {:?}", stretch.bytes);
                }
            }
        }
        assert!(Lines::new(&[b'a'; MARK_BYTES as usize]).marks.is_empty(), "a short line has none");
    }

    #[test]
    fn positions_outside_the_text_clamp() {
        let text = "a𝄞\nb".as_bytes();
        let lines = Lines::new(text);
        assert_eq!(lines.offset(text, Position::new(0, 99), Encoding::Utf16), 5, "a line's end, before its newline");
        assert_eq!(lines.offset(text, Position::new(9, 0), Encoding::Utf16), 7, "the text's end");
        assert_eq!(lines.offset(text, Position::new(0, 2), Encoding::Utf16), 1, "inside a surrogate pair");
        assert_eq!(lines.position(text, 3, Encoding::Utf16), Position::new(0, 1), "inside a character");
        assert_eq!(lines.position(text, 99, Encoding::Utf16), Position::new(1, 1));
    }

    #[test]
    fn positions_count_each_byte_that_is_no_utf8() {
        let text = b"a\xff\xfeb";
        let lines = Lines::new(text);
        for encoding in ENCODINGS {
            assert_eq!(lines.position(text, 3, encoding), Position::new(0, 3));
            assert_eq!(lines.offset(text, Position::new(0, 3), encoding), 3);
        }
    }

    #[test]
    fn changes_apply_in_order_to_the_text_before_them() {
        let uri = path_uri(Path::new("/project/main.nl")).expect("a path is a URI");
        let mut document = Document::new(uri, 1, "a𝄞b\nc".to_owned());
        let after = Range::new(Position::new(0, 3), Position::new(0, 4));
        let first = Range::new(Position::new(0, 0), Position::new(0, 1));
        document.change(2, vec![change(Some(after), "é\n"), change(Some(first), "")], Encoding::Utf16);
        assert_eq!((document.version, document.text.as_slice()), (2, "𝄞é\n\nc".as_bytes()));
        document.change(3, vec![change(None, "new")], Encoding::Utf16);
        assert_eq!((document.version, document.text.as_slice()), (3, b"new".as_slice()));
    }

    #[test]
    fn an_overlay_lists_the_open_documents_with_the_files() {
        let files = Platform::simulated(Seed(0), Faults::NONE).files;
        files.write(Path::new("/project/game/world.nl"), b"").expect("the file writes");
        let mut documents = Documents::new();
        for path in ["/project/game/enemy.nl", "/project/game/world.nl", "/project/ui/menu/start.nl"] {
            let uri = path_uri(Path::new(path)).expect("a path is a URI");
            documents.insert(PathBuf::from(path), Document::new(uri, 1, String::new()));
        }
        let overlay = Overlay::new(files, &documents);
        let listed = |path: &str| overlay.read_dir(Path::new(path)).map_err(|error| error.kind());
        let paths = |paths: &[&str]| Ok(paths.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(listed("/project"), paths(&["/project/game", "/project/ui"]));
        assert_eq!(listed("/project/game"), paths(&["/project/game/enemy.nl", "/project/game/world.nl"]));
        assert_eq!(listed("/project/ui/menu"), paths(&["/project/ui/menu/start.nl"]));
        assert_eq!(listed("/project/ui/menu/start.nl"), Err(io::ErrorKind::NotFound));
        assert!(overlay.exists(Path::new("/project/ui")));
    }

    #[test]
    fn uris_give_their_paths_back() {
        for path in ["/project/main.nl", "/project/with space/ä#1?.nl", "/100%/[x].nl"] {
            let uri = path_uri(Path::new(path)).expect("a path is a URI");
            assert_eq!(uri_path(&uri), Some(PathBuf::from(path)), "{}", uri.as_str());
        }
        let parsed = |text: &str| uri_path(&Uri::from_str(text).expect("a URI"));
        assert_eq!(parsed("FILE:///project/main.nl"), Some(PathBuf::from("/project/main.nl")));
        assert_eq!(parsed("file://localhost/a.nl"), Some(PathBuf::from("/a.nl")));
        assert_eq!(parsed("untitled:Untitled-1"), None);
        assert_eq!(parsed("file://server/a.nl"), None);
    }
}
