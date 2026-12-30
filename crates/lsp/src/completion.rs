//! Completion, signature help and the imports of an unknown name, R-438, R-439, R-146: `frontend::completion`'s answers
//! in the protocol's shapes.

use std::sync::Arc;

use frontend::completion::{self, ItemKind, Outside, OutsideScope, SignatureDescribed};
use frontend::database::{Database, SourceFile};
use frontend::syntax::name_joined;
use lsp_types::{
    CodeAction, CodeActionKind, CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionList,
    CompletionTextEdit, Documentation, ParameterInformation, ParameterLabel, SignatureHelp, SignatureInformation,
    TextEdit, Uri, WorkspaceEdit,
};

use crate::document::{Encoding, Lines};
use crate::hints::import_edits;

/// What may stand at `offset` of an open document.
pub fn completion(
    database: &Database,
    file: SourceFile,
    offset: u32,
    outside: Outside<'_>,
    encoding: Encoding,
) -> CompletionList {
    let found = completion::complete(database, file, offset, outside);
    let text = database.text(file).bytes();
    let lines = Lines::new(text);
    let replaced = lines.range(text, found.replaced, encoding);
    let mut items = Vec::with_capacity(found.items.len());
    for (position, item) in found.items.into_iter().enumerate() {
        let imports = import_edits(&lines, text, item.import.as_slice(), encoding);
        items.push(CompletionItem {
            kind: Some(item_kind(item.kind)),
            sort_text: Some(format!("{position:05}")),
            additional_text_edits: (!imports.is_empty()).then_some(imports),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(replaced, item.text))),
            label_details: item
                .scope
                .map(|scope| CompletionItemLabelDetails { detail: None, description: Some(scope) }),
            detail: (!item.detail.is_empty()).then_some(item.detail),
            label: item.label,
            ..CompletionItem::default()
        });
    }
    CompletionList { is_incomplete: found.incomplete, items }
}

fn item_kind(kind: ItemKind) -> CompletionItemKind {
    match kind {
        ItemKind::Constant => CompletionItemKind::CONSTANT,
        ItemKind::Function => CompletionItemKind::FUNCTION,
        ItemKind::Type => CompletionItemKind::STRUCT,
        ItemKind::Scope => CompletionItemKind::MODULE,
        ItemKind::Directory => CompletionItemKind::FOLDER,
        ItemKind::Local | ItemKind::Argument => CompletionItemKind::VARIABLE,
        ItemKind::Field => CompletionItemKind::FIELD,
        ItemKind::Keyword => CompletionItemKind::KEYWORD,
    }
}

/// The overloads of the call around `offset` of an open document.
pub fn signature_help(database: &Database, file: SourceFile, offset: u32) -> Option<SignatureHelp> {
    let help = completion::call_help(database, file, offset)?;
    Some(SignatureHelp {
        signatures: help.signatures.iter().map(signature_information).collect(),
        active_signature: Some(help.active as u32),
        active_parameter: help.parameter.map(|parameter| parameter as u32),
    })
}

fn signature_information(signature: &SignatureDescribed) -> SignatureInformation {
    let parameters = signature.parameters.iter().map(|parameter| ParameterInformation {
        label: ParameterLabel::Simple(parameter.label()),
        documentation: None,
    });
    let documentation = signature.documentation.clone();
    SignatureInformation {
        label: signature.label(),
        documentation: (!documentation.is_empty()).then_some(Documentation::String(documentation)),
        parameters: Some(parameters.collect()),
        active_parameter: None,
    }
}

/// An unknown name of a document, by its bytes and the diagnostic that reports it.
pub struct UnknownName {
    pub bytes: [u32; 2],
    pub diagnostic: lsp_types::Diagnostic,
}

/// One action for each scope that has the unknown name: it writes `scope.name` and adds the import that needs.
pub fn import_actions(
    database: &Database,
    file: SourceFile,
    unknown: &UnknownName,
    outside: &[Arc<OutsideScope>],
    uri: &Uri,
    encoding: Encoding,
) -> Vec<CodeAction> {
    let text = database.text(file).bytes();
    let lines = Lines::new(text);
    let [start, end] = unknown.bytes;
    let written = name_joined(&text[start as usize..end as usize]);
    let name = String::from_utf8_lossy(&written);
    let mut actions = Vec::new();
    for fix in completion::name_fixes(database, file, &name, outside) {
        let title = match &fix.import {
            Some(_) => format!("import `{}` and write `{}`", fix.path, fix.text),
            None => format!("write `{}`", fix.text),
        };
        let mut edits = import_edits(&lines, text, fix.import.as_slice(), encoding);
        edits.push(TextEdit::new(lines.range(text, unknown.bytes, encoding), fix.text));
        actions.push(CodeAction {
            title,
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![unknown.diagnostic.clone()]),
            edit: Some(WorkspaceEdit::new([(uri.clone(), edits)].into_iter().collect())),
            ..CodeAction::default()
        });
    }
    actions
}
