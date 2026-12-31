//! `file.embed(path)`, R-105: a file's bytes as a compile time `Slice(*u8)`. The loader has read the file, whose
//! content is an input of the body checked here. The bytes lie beside the body's text, `Expression::Bytes`, as those of
//! `gpu.spirv` do, `shaders.rs`.

use std::path::Path;

use super::signatures::string_value;
use super::types::count_type;
use super::{BodyChecker, Expression, Type};
use crate::database::{self as queries, Declaration, EmbedContent, ForeignFile};
use crate::diagnostic::{Code, Diagnostic};
use crate::lang::Scalar;
use crate::loader::embed_key;
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    pub(super) fn embed_check(&mut self, call: NodeIndex, path_node: NodeIndex) -> u32 {
        // The loader reads the files before any constant has a value, so it finds a path that is a string alone.
        if self.view.kind(path_node) != NodeKind::String {
            harness::not_supported("P5");
        }
        // An invalid string has its own error.
        let Some(path) = string_value(&self.view, path_node) else { return self.string_check(path_node, None) };
        if Path::new(&path).is_absolute() {
            let message = format!("`{path}` is absolute, and a file is embedded by its path from this file");
            return self.embed_refuse(Code::ImportUnresolved, message, path_node);
        }

        let calling = self.call_written_in(call).file(self.db).path(self.db);
        let Some(embedded) = queries::embedded_file(self.db, &embed_key(calling, &path)) else {
            // `embed` under another name, which the loader does not look for.
            harness::not_supported("P5");
        };
        match embedded.content(self.db) {
            EmbedContent::Bytes(bytes) => self.constant_bytes_push(bytes, &path, path_node),
            EmbedContent::Outside(foreign) => {
                let error = foreign_file_error(&path, foreign).with_primary(self.view.span(path_node), "embedded here");
                self.body.diagnostics.push(error);
                self.error_expression()
            }
            EmbedContent::Failed(error) => {
                let message = format!("`{path}` does not read: {error}");
                self.embed_refuse(Code::ReadFailed, message, path_node)
            }
        }
    }

    /// The `Slice(*u8)` over the bytes that `source`, named at `node`, stands for at compile time.
    pub(super) fn constant_bytes_push(&mut self, bytes: &[u8], source: &str, node: NodeIndex) -> u32 {
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, false);
        let Some(slice) = self.byte_slice(byte_pointer, node) else { return self.error_expression() };
        if !text_has_room(self.body.text.len(), bytes.len()) {
            let message = format!(
                "`{source}` holds {} bytes, and with it this body's text passes the 4 GiB that a body may hold",
                bytes.len()
            );
            return self.embed_refuse(Code::TypeTooLarge, message, node);
        }
        let text_end = |text: &[u8]| u32::try_from(text.len()).expect("`text_has_room` said that the text fits");
        let start = text_end(&self.body.text);
        self.body.text.extend_from_slice(bytes);
        let end = text_end(&self.body.text);
        let start = self.push(Expression::Bytes { start, end }, byte_pointer);
        let count = self.literal_push(bytes.len() as u128, count_type(self.db));
        self.struct_push(vec![0, start, 1, count], slice)
    }

    /// The declaration whose file holds the call: the template whose quote wrote it, R-271, the struct whose field's
    /// default it is, or the one being checked.
    fn call_written_in(&self, call: NodeIndex) -> Declaration {
        if let Some(template) = self.view.expanded.and_then(|expanded| expanded.call_template(call)) {
            return template;
        }
        self.default_open.map_or(self.holder.declaration(self.db), |default| default.declaration)
    }

    fn embed_refuse(&mut self, code: Code, message: String, path_node: NodeIndex) -> u32 {
        self.error(code, message, self.view.span(path_node), "embedded here");
        self.error_expression()
    }
}

/// The error of a file outside the calling file's repository, R-105, with the root that was taken for the project's.
fn foreign_file_error(path: &str, foreign: &ForeignFile) -> Diagnostic {
    let reached = foreign.reached.display();
    let Some(project) = &foreign.project else {
        let message = format!("`{path}` is `{reached}`, which this file's repository does not own");
        return Diagnostic::error(Code::ImportUnresolved, message);
    };
    let directory = project.directory.display();
    let message = format!("`{path}` is `{reached}`, which this file's project, `{directory}`, does not own");
    let error = Diagnostic::error(Code::ImportUnresolved, message);
    if project.has_build_file {
        return error.with_help(format!("`{directory}` is the project, since it holds the nearest `build.nl`"));
    }
    error.with_help(format!(
        "no directory above this file holds a `build.nl`, so the project is `{directory}` alone: a `build.nl` above \
         both files makes them one project"
    ))
}

/// Whether a body's text takes the bytes: a row names its text by two `u32` offsets.
fn text_has_room(text_bytes: usize, added_bytes: usize) -> bool {
    text_bytes.checked_add(added_bytes).is_some_and(|end| u32::try_from(end).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_s_text_ends_at_the_last_offset_a_row_holds() {
        let offset_max = u32::MAX as usize;
        assert!(text_has_room(0, offset_max));
        assert!(text_has_room(10, offset_max - 10));
        assert!(!text_has_room(10, offset_max - 9), "two files that fit alone may not fit together");
        assert!(!text_has_room(0, offset_max + 11), "its end would wrap to 10");
        assert!(!text_has_room(1, usize::MAX));
    }
}
