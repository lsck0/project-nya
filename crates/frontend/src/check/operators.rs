//! A file's operator and conversion declarations, R-044, R-269, indexed for the choice of an operator use, and its
//! attached functions, R-185. Those of an outlined file of `std/` are in no index: a use looks its own up by name, so
//! none is read before a program names it.

use std::sync::Arc;

use super::generics::attached_name;
use super::names::{Found, OwnMembers, Scope, path_walk, type_members};
use super::scopes::imported_files;
use super::signatures::operator_written;
use super::{
    BodyChecker, Db, OperatorSignature, Owner, Signature, SignatureKind, Type, View, declaration_kind,
    declaration_name, declaration_name_span, name_lost, prelude, program_files,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Expands, NameEntry, Program, SourceFile, name_text,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::outline::{Outline, OutlineEntry, name_key};
use crate::syntax::{NodeKind, TokenKind};

/// An operator or conversion that a file declares, `T.(_ + _)` or `T.(_)`, by what its name says: its symbol, a range
/// of `Operators::text`, and its owner, `None` where the name alone does not tell it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OperatorEntry {
    pub declaration: Declaration,
    owner: Option<Owner>,
    symbol: [u32; 2],
}
const _: () = assert!(size_of::<OperatorEntry>() == 20);

/// Every operator and conversion of one file, from names alone, sorted by symbol, those of one symbol in source order.
/// A use reads the signatures of the operators it may mean and of no other, since another one may need the constant
/// that the use stands in, R-198.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operators {
    pub entries: Vec<OperatorEntry>,
    /// The symbols, one after another.
    text: String,
}

/// The operators of a key: the first found with what it gives, how many there are, and whether one of an outlined file
/// under the name has an error of its own, so that none of the key is no second one, R-380.
#[derive(Clone, Copy, Debug, Default)]
pub struct OperatorMatches {
    pub first: Option<(Declaration, Type)>,
    pub count: usize,
    pub mistaken: bool,
}

impl OperatorMatches {
    fn add(&mut self, declaration: Declaration, result: Type) {
        self.count += 1;
        self.first = self.first.or(Some((declaration, result)));
    }

    /// The operator found, where it is one.
    pub(super) fn only(&self) -> Option<Declaration> {
        self.first.filter(|_| self.count == 1).map(|(declaration, _)| declaration)
    }
}

/// The operators `symbol` over `left` and `right`, with an empty symbol the conversions into `left` from `right`, or
/// with a prefix one, `-_`, those over the operand given as both, and whether a syntax error could have lost one. They
/// stand in `language/core` for the scalars and in the scope of each declared type, R-044, a pointer's its pointee's.
/// What another scope attaches and the free ones are `attached_find`'s.
pub(super) fn operators_find(db: Db<'_>, symbol: &str, left: Type, right: Type) -> (OperatorMatches, bool) {
    let declaring = |mut operand: Type| {
        while let Some((pointee, _)) = operand.pointee(db) {
            operand = pointee;
        }
        operand.as_declared(db).map(|(declaration, _)| declaration.file(db))
    };
    let mut found = OperatorMatches::default();
    // The prelude's file and each operand's, each once.
    let mut files = [prelude(db), declaring(left), declaring(right)];
    for index in 1..files.len() {
        if files[..index].contains(&files[index]) {
            files[index] = None;
        }
    }
    for file in files.into_iter().flatten().filter(|&file| !queries::is_outlined(db, file)) {
        let add = |operator, result| found.add(operator, result);
        let is_mistaken = whole_operators_visit(db, file, symbol, left, right, add);
        found.mistaken |= is_mistaken;
    }
    let add = |operator, result| found.add(operator, result);
    let is_mistaken = outlined_operators_visit(db, symbol, [left, right], |file| files.contains(&Some(file)), add);
    found.mistaken |= is_mistaken;
    let lost = found.count == 0 && files.into_iter().flatten().any(|file| name_lost(db, file, "_"));
    (found, lost)
}

impl BodyChecker<'_> {
    /// `operators_find` without an operator that its scope keeps to itself, R-222.
    pub(super) fn operators_seen(&self, symbol: &str, left: Type, right: Type) -> (OperatorMatches, bool) {
        let (found, lost) = operators_find(self.db, symbol, left, right);
        let is_hidden = found.first.is_some_and(|(declaration, _)| self.is_operator_hidden(declaration, symbol));
        if is_hidden {
            (OperatorMatches { mistaken: found.mistaken, ..Default::default() }, lost)
        } else {
            (found, lost)
        }
    }

    fn is_operator_hidden(&self, declaration: Declaration, symbol: &str) -> bool {
        let file = declaration.file(self.db);
        if file == self.scope.file || Some(file) == prelude(self.db) {
            return false;
        }
        let signature = queries::declaration_signature(self.db, declaration);
        let SignatureKind::Operator(operator) = &signature.kind else { return false };
        let Some(owner) = Owner::of(self.db, operator.owner) else { return false };
        let attached = attached_in(self.db, &[file], owner, &operator_key(symbol));
        attached.iter().any(|attached| attached.declaration == declaration && !attached.public)
    }
}

/// Gives `visit` the operators of the key that a file read whole declares, each with its result, and says whether one
/// needs itself. A duplicate counts with the first, since its own error is the only one, R-186.
fn whole_operators_visit(
    db: Db<'_>,
    file: SourceFile,
    symbol: &str,
    left: Type,
    right: Type,
    mut visit: impl FnMut(Declaration, Type),
) -> bool {
    // A conversion is its target's.
    let owners = [left, if symbol.is_empty() { left } else { right }].map(|operand| owner_of_operand(db, operand));
    let mut is_mistaken = false;
    let mut matching: Vec<Arc<Signature>> = Vec::new();
    for declaration in queries::file_operators(db, file).named(symbol, &owners) {
        let signature = queries::declaration_signature(db, declaration);
        is_mistaken |= signature.is_cyclic;
        let SignatureKind::Operator(operator) = &signature.kind else { continue };
        let is_duplicate = matching.iter().any(|earlier| is_alike(earlier, operator));
        if operand_types(operator.owner, &operator.function.parameters) != (left, right) || is_duplicate {
            continue;
        }
        visit(declaration, operator.function.result);
        matching.push(signature);
    }
    is_mistaken
}

/// The owner of what is attached to an operand's type, or to what it points to.
fn owner_of_operand(db: Db<'_>, mut operand: Type) -> Option<Owner> {
    while let Some((pointee, _)) = operand.pointee(db) {
        operand = pointee;
    }
    Owner::of(db, operand)
}

/// Whether `signature` is an operator of the owner, the parameters and the result of `operator`, so that no use tells
/// two of one symbol apart, R-186.
pub(super) fn is_alike(signature: &Signature, operator: &OperatorSignature) -> bool {
    let SignatureKind::Operator(other) = &signature.kind else { return false };
    other.owner == operator.owner
        && other.function.parameters == operator.function.parameters
        && other.function.result == operator.function.result
}

/// Each operator of the key that one of `files` declares, with what it gives.
pub(super) struct DeclaredOperators {
    pub(super) operators: Vec<(Declaration, Type)>,
    /// Whether an error of its own or a syntax error could hide one, so that none of the key is no second error, R-380.
    pub(super) is_uncertain: bool,
}

/// The operators `operators_find` counts, of `files` alone.
pub(super) fn operators_in(
    db: Db<'_>,
    files: &[SourceFile],
    symbol: &str,
    left: Type,
    right: Type,
) -> DeclaredOperators {
    let mut operators = Vec::new();
    let mut add = |operator, result| operators.push((operator, result));
    let mut is_mistaken = false;
    for &file in files.iter().filter(|&&file| !queries::is_outlined(db, file)) {
        is_mistaken |= whole_operators_visit(db, file, symbol, left, right, &mut add);
    }
    is_mistaken |= outlined_operators_visit(db, symbol, [left, right], |file| files.contains(&file), add);
    let is_uncertain = is_mistaken || files.iter().any(|&file| name_lost(db, file, "_"));
    DeclaredOperators { operators, is_uncertain }
}

/// Gives `visit` the operators of the key that an outlined file attaches to a type of either operand, where `is_asked`
/// holds of the file, each with its result, and says whether one under the name has an error of its own.
fn outlined_operators_visit<IsAsked, Visit>(
    db: Db<'_>,
    symbol: &str,
    [left, right]: [Type; 2],
    is_asked: IsAsked,
    mut visit: Visit,
) -> bool
where
    IsAsked: Fn(SourceFile) -> bool,
    Visit: FnMut(Declaration, Type),
{
    let name = match symbol {
        "" => ["_", "", ""],
        prefix if prefix.ends_with('_') => [prefix, "", ""],
        symbol => ["_", symbol, "_"],
    };
    let mut is_mistaken = false;
    let owner = left.owner(db);
    // A conversion is its target's.
    let other = Some(right.owner(db)).filter(|other| !symbol.is_empty() && *other != owner);
    for owner in [Some(owner), other].into_iter().flatten().filter(|owner| !owner.is_empty()) {
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key(owner, name));
        for attached in outlined.iter().filter(|attached| is_asked(attached.declaration.file(db))) {
            let signature = queries::declaration_signature(db, attached.declaration);
            is_mistaken |= signature.is_mistaken();
            let SignatureKind::Operator(OperatorSignature { owner, function, .. }) = &signature.kind else { continue };
            if operand_types(*owner, &function.parameters) == (left, right) {
                visit(attached.declaration, function.result);
            }
        }
    }
    is_mistaken
}

/// The types an operator is found by: `(left, right)` for a binary operator, `(target, source)` for a conversion, and
/// for a prefix one its owner and its operand, which are one type.
fn operand_types(owner: Type, parameters: &[Type]) -> (Type, Type) {
    match parameters {
        [source] => (owner, *source),
        [left, right] => (*left, *right),
        _ => (Type::ERROR, Type::ERROR),
    }
}

impl Operators {
    fn symbol(&self, entry: &OperatorEntry) -> &str {
        &self.text[entry.symbol[0] as usize..entry.symbol[1] as usize]
    }

    /// The operators of `symbol` that one of `owners` may own, in source order.
    pub(super) fn named(&self, symbol: &str, owners: &[Option<Owner>]) -> Vec<Declaration> {
        let start = self.entries.partition_point(|entry| self.symbol(entry) < symbol);
        let of_symbol = self.entries[start..].iter().take_while(|entry| self.symbol(entry) == symbol);
        let owned = of_symbol.filter(|entry| entry.owner.is_none() || owners.contains(&entry.owner));
        owned.map(|entry| entry.declaration).collect()
    }
}

/// The type that an owner's spelling names where `declaration` stands, from names alone; `None` where it takes a
/// signature to tell.
fn owner_named(db: Db<'_>, declaration: Declaration, spelled: &str) -> Option<Owner> {
    if spelled.is_empty() {
        return Some(Owner::Free);
    }
    match path_walk(db, Scope::of(db, declaration), &[spelled]).found {
        Found::Scalar(scalar) => Some(Owner::Scalar(scalar)),
        found => {
            let owner = found.declaration()?;
            (declaration_kind(db, owner) == Some(DeclarationKind::Type)).then_some(Owner::Declared(owner))
        }
    }
}

/// An attached function, `T.name` or `T.(_[_])`, or a free operator, `(_ .. _)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Attached {
    pub declaration: Declaration,
    pub public: bool,
}
const _: () = assert!(size_of::<Attached>() == 8);

/// An attachment under its key, its owner's and its own name as ranges of `Attachments::text`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct AttachmentEntry {
    owner: [u32; 2],
    name: [u32; 2],
    attached: Attached,
}
const _: () = assert!(size_of::<AttachmentEntry>() == 24);

/// Every attached function and free operator of a file read whole, from syntax alone, sorted by name, those of one name
/// in source order, so a call finds its candidates by binary search. An owner is its spelling, which may be an alias's: a
/// candidate's signature says which type it means.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Attachments {
    entries: Vec<AttachmentEntry>,
    /// The entries by their owner's spelling, those of one in the order of `entries`.
    by_owner: Vec<u32>,
    text: String,
}

impl Attachments {
    fn text_of(&self, range: [u32; 2]) -> &str {
        &self.text[range[0] as usize..range[1] as usize]
    }

    /// The candidates named `name`, each with its owner's spelling, a free operator's empty.
    fn find(&self, name: &str) -> impl Iterator<Item = (&str, Attached)> {
        let start = self.entries.partition_point(|entry| self.text_of(entry.name) < name);
        let count = self.entries[start..].partition_point(|entry| self.text_of(entry.name) == name);
        self.entries[start..start + count].iter().map(|entry| (self.text_of(entry.owner), entry.attached))
    }

    /// What is attached to the owner spelled `owner`, each with its name.
    fn of_owner(&self, owner: &str) -> impl Iterator<Item = (&str, Attached)> {
        let owner_of = |index: u32| self.text_of(self.entries[index as usize].owner);
        let start = self.by_owner.partition_point(|&index| owner_of(index) < owner);
        let count = self.by_owner[start..].partition_point(|&index| owner_of(index) == owner);
        let entries = self.by_owner[start..start + count].iter().map(|&index| &self.entries[index as usize]);
        entries.map(|entry| (self.text_of(entry.name), entry.attached))
    }
}

/// The key of what `owner.name` finds in an outline, the name given in parts: a member's is a word, an operator's stands
/// in parentheses.
fn attached_key(owner: &str, name: [&str; 3]) -> u64 {
    let is_word_byte = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
    let is_word = name != ["_", "", ""] && name.iter().all(|part| part.bytes().all(is_word_byte));
    let dot = if owner.is_empty() { "" } else { "." };
    let [open, close] = if is_word { ["", ""] } else { ["(", ")"] };
    let [first, second, third] = name;
    name_key([owner, dot, open, first, second, third, close].map(str::as_bytes))
}

/// The functions `owner.name`, a free operator's owner empty, that a use in `around` finds, R-222: those of the scope
/// declaring the owner, `language/core` for a scalar, which win over what `around` and the scopes that it imports attach to
/// the type. A free operator is found in `language/core`, in `around` and in the scopes it imports, together, R-192.
pub(super) fn attached_find(db: Db<'_>, around: SourceFile, owner: Owner, name: &str) -> Vec<Attached> {
    let declaring = match owner {
        // A type of a body has its members in the body.
        Owner::Declared(declared) if declared.owner(db).is_some() => return body_attached(db, declared, name),
        Owner::Declared(declared) => Some(declared.file(db)),
        Owner::Scalar(_) | Owner::Free => prelude(db),
    };
    let mut found = declaring.map(|file| attached_seen(db, around, &[file], owner, name)).unwrap_or_default();
    if owner != Owner::Free && (!found.is_empty() || declaring == Some(around)) {
        return found;
    }
    let mut foreign = vec![around];
    foreign.extend(&imported_files(db, around).files);
    foreign.retain(|&file| Some(file) != declaring);
    found.extend(attached_seen(db, around, &foreign, owner, name));
    found
}

/// The functions `owner.name` of `files` that `around` sees: its own, and the `pub` ones of any other.
fn attached_seen(db: Db<'_>, around: SourceFile, files: &[SourceFile], owner: Owner, name: &str) -> Vec<Attached> {
    let mut found = attached_in(db, files, owner, name);
    found.retain(|attached| attached.public || attached.declaration.file(db) == around);
    found
}

/// Why no use reaches an attached function: a field of its type has its name, R-185, or the scope that declares its
/// type attaches one of the name itself, R-222.
pub(crate) fn attachment_unreached(db: Db<'_>, declaration: Declaration) -> Option<Diagnostic> {
    let signature = queries::declaration_signature(db, declaration);
    // One with an error of its own says nothing more.
    if signature.is_mistaken() {
        return None;
    }
    let (owner, name) = match &signature.kind {
        SignatureKind::Attached(attached) => (attached.owner, name_text(db, attached.name).to_owned()),
        SignatureKind::Operator(operator) => {
            let symbol = name_text(db, operator.operator);
            // A conversion belongs to either of its types, R-044.
            if symbol.is_empty() {
                return None;
            }
            (Owner::of(db, operator.owner)?, operator_key(symbol))
        }
        _ => return None,
    };
    let own_name = || {
        let span = declaration_name_span(db, declaration)?;
        Some(Span::new(FileId(0), span.start, span.end))
    };
    if let Owner::Declared(owner) = owner
        && struct_fields_named(db, owner, &name)
    {
        let message =
            format!("`{}` has a field `{name}`, which every use of the name means", declaration_name(db, owner));
        return Some(Diagnostic::error(Code::NameTaken, message).with_primary(own_name()?, "a field's name"));
    }
    // A member of a type, `P.g`, has its error from `member_diagnostics`, at its declaration, once.
    if matches!(owner, Owner::Declared(_)) && declaration_name(db, declaration).contains('.') {
        return None;
    }
    let around: SourceFile = declaration.file(db);
    let declaring = match owner {
        Owner::Free => None,
        Owner::Scalar(_) => prelude(db),
        Owner::Declared(owner) => Some(owner.file(db)),
    };
    let declaring = declaring.filter(|&file| file != around)?;
    let taken = attached_seen(db, around, &[declaring], owner, &name).first()?.declaration;
    let message = "the scope that declares this type attaches this name to it, and a use finds that one alone";
    let error = Diagnostic::error(Code::NameTaken, message.to_owned()).with_primary(own_name()?, "attached again here");
    Some(error.with_secondary(declaration_name_span(db, taken)?, "attached here"))
}

/// Whether a declared struct has a field of the name.
pub(super) fn struct_fields_named(db: Db<'_>, declared: Declaration, name: &str) -> bool {
    let signature = queries::declaration_signature(db, declared);
    let SignatureKind::Struct(fields) = &signature.kind else { return false };
    fields.iter().any(|field| name_text(db, field.name) == name)
}

/// The name under which `Attachments` hold the operator of a symbol, `_+_` of `+`, `_ in _` of `in` and `-_` of a
/// prefix one.
pub(super) fn operator_key(symbol: &str) -> String {
    // The symbols of `language/core` and of most programs are one run of these bytes, which `operator_name_key` leaves
    // between its two holes as they are.
    let is_plain = |byte: u8| b"+-*/%&|^~<>=!?@#$.:".contains(&byte);
    if !symbol.is_empty() && symbol.bytes().all(is_plain) {
        return format!("_{symbol}_");
    }
    if symbol.ends_with('_') { symbol.to_owned() } else { operator_name_key(&format!("(_ {symbol} _)")) }
}

/// An operator's name as a declaration writes it, `(_ + _)` of `_+_`, from the name `Attachments` hold it by.
pub(super) fn operator_form(name: &str) -> String {
    match operator_parts(name)[..] {
        ["_", symbol, "_"] => format!("(_ {symbol} _)"),
        _ => format!("({})", name.replace("]=_", "] = _")),
    }
}

/// An operator as an error writes it: the symbol between its operands, or its whole form, `(shout _)`.
pub(super) fn operator_shown(name: &str) -> String {
    match operator_parts(name)[..] {
        ["_", symbol, "_"] => symbol.to_owned(),
        _ => operator_form(name),
    }
}

/// The first word or symbol of an operator's name, which every use of it writes: `+` of `_+_` and `[` of `_[_]`.
pub(super) fn operator_word(name: &str) -> &str {
    operator_parts(name).into_iter().find(|&part| part != "_").unwrap_or_default()
}

/// Whether a name that `Attachments` hold is an operator's and no function's.
pub(super) fn is_operator_name(name: &str) -> bool {
    operator_parts(name).len() > 1
}

/// The functions `owner.name` of a type that a function's body declares, which stand in the same block.
fn body_attached(db: Db<'_>, owner: Declaration, name: &str) -> Vec<Attached> {
    let found = type_members(db, owner, name, &|alias| Some(queries::alias_target(db, alias)));
    let Ok(OwnMembers { table, positions }) = found else { return Vec::new() };
    let members = positions.iter().map(|&position| table.ordered(position as usize));
    let functions = members.filter(|entry| entry.kind == DeclarationKind::Function);
    functions.map(|entry| Attached { declaration: entry.declaration, public: true }).collect()
}

/// The functions `owner.name` that one of `files` declares, so what else the program holds of `std/` changes no call.
/// One with an error of its own that hides which type it is attached to is among them, so a call of it says nothing
/// more.
pub(super) fn attached_in(db: Db<'_>, files: &[SourceFile], owner: Owner, name: &str) -> Vec<Attached> {
    let written = match owner {
        Owner::Free => String::new(),
        Owner::Scalar(scalar) => scalar.to_string(),
        Owner::Declared(declared) => declaration_name(db, declared).to_owned(),
    };
    let is_owners = |spelled: &str, attached: Attached| {
        // The signature of another type's function may need the constant that asks, R-198.
        if spelled != written && owner_named(db, attached.declaration, spelled).is_some_and(|named| named != owner) {
            return false;
        }
        let signature = queries::declaration_signature(db, attached.declaration);
        match &signature.kind {
            SignatureKind::Attached(found) => found.owner == owner,
            SignatureKind::Operator(found) => Owner::of(db, found.owner) == Some(owner),
            _ => spelled == written && signature.is_mistaken(),
        }
    };
    let mut found = Vec::new();
    for &file in files.iter().filter(|&&file| !queries::is_outlined(db, file)) {
        let attachments = queries::file_attachments(db, file);
        let named = attachments.find(name).filter(|&(spelled, attached)| is_owners(spelled, attached));
        found.extend(named.map(|(_, attached)| attached));
    }
    let outlined = queries::outlined_attached(db, Program::get(db), attached_key(&written, [name, "", ""]));
    let named = outlined.iter().copied().filter(|attached| files.contains(&attached.declaration.file(db)));
    found.extend(named.filter(|&attached| is_owners(&written, attached)));
    found
}

/// Whether a file other than `language/core` attaches `owner.name`, which `around` sees: `attached_find` of it without the
/// prelude's own, which most uses have only. What the files that `around` reads attach under the name is looked at
/// first, since nothing there ends it, and only a name found there is asked again whole.
pub(super) fn attached_beside_core(db: Db<'_>, around: SourceFile, owner: Owner, name: &str) -> bool {
    let core = prelude(db);
    let mut files = vec![around];
    files.extend(&imported_files(db, around).files);
    // A type of a body has its members in the body, which no file's attachments hold.
    let is_local = matches!(owner, Owner::Declared(declared) if declared.owner(db).is_some());
    if let Owner::Declared(declared) = owner {
        files.push(declared.file(db));
    }
    files.retain(|&file| Some(file) != core);
    if !is_local && attached_in(db, &files, owner, name).is_empty() {
        return false;
    }
    attached_find(db, around, owner, name).iter().any(|found| Some(found.declaration.file(db)) != core)
}

/// A function `owner.name` that any file attaches to a declared type.
pub(crate) fn attached_anywhere(db: Db<'_>, owner: Declaration, name: &str) -> Option<Declaration> {
    let attached = if owner.owner(db).is_some() {
        body_attached(db, owner, name)
    } else {
        attached_in(db, Program::get(db).files(db), Owner::Declared(owner), name)
    };
    attached.first().map(|found| found.declaration)
}

/// The functions that the files read whole attach to any type under `name`.
pub(crate) fn attached_named(db: Db<'_>, name: &str) -> Vec<Declaration> {
    let mut named = Vec::new();
    for &file in Program::get(db).files(db).iter().filter(|&&file| !queries::is_outlined(db, file)) {
        let attachments = queries::file_attachments(db, file);
        named.extend(attachments.find(name).map(|(_, attached)| attached.declaration));
    }
    named
}

/// Whether the file declaring a type attaches a literal hook to it, `T.(.{ _ })`, R-280.
pub(super) fn has_literal_hook(db: Db<'_>, declared: Declaration) -> bool {
    const LITERAL_HOOK: &str = ".{_}";
    let (file, owner) = (declared.file(db), declaration_name(db, declared));
    if queries::is_outlined(db, file) {
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key(owner, [LITERAL_HOOK, "", ""]));
        return outlined.iter().any(|attached| attached.declaration.file(db) == file);
    }
    queries::file_attachments(db, file).find(LITERAL_HOOK).any(|(spelled, _)| spelled == owner)
}

/// The type operators `type.(...)` of `language/core` under a name, R-034.
pub(super) fn type_operators(db: Db<'_>, core: SourceFile, name: &str) -> Vec<Declaration> {
    if queries::is_outlined(db, core) {
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key("type", [name, "", ""]));
        let declared = outlined.iter().map(|attached| attached.declaration);
        return declared.filter(|declaration| declaration.file(db) == core).collect();
    }
    let attachments = queries::file_attachments(db, core);
    let named = attachments.find(name).filter(|&(owner, _)| owner == "type");
    named.map(|(_, attached)| attached.declaration).collect()
}

/// `outlined_attached`'s body.
pub(crate) fn outlined_attached_build(db: Db<'_>, key: u64) -> Vec<Attached> {
    let declares =
        |file: SourceFile| queries::outline_keys(db, file).is_some_and(|keys| keys.binary_search(&key).is_ok());
    let files = program_files(db).iter().filter(|&&file| declares(file));
    let tables = files.map(|&file| queries::outline_named(db, file, key));
    let functions = tables.flat_map(|table| {
        let functions = table.entries.iter().filter(|entry| entry.kind == DeclarationKind::Function);
        let attached = functions
            .filter(|entry| !(entry.expands == Expands::Operator && queries::is_template(db, entry.declaration)));
        attached.map(|entry| Attached { declaration: entry.declaration, public: entry.public }).collect::<Vec<_>>()
    });
    functions.collect()
}

/// The entries of an outlined file for what it attaches to the type spelled `owner`, in source order.
fn outlined_of_owner<'outline>(
    db: Db<'_>,
    file: SourceFile,
    outline: &'outline Outline,
    owner: &str,
    kind: DeclarationKind,
) -> impl Iterator<Item = &'outline OutlineEntry> {
    outline.entries.iter().filter(move |entry| {
        (entry.owner_end - entry.name[0]) as usize == owner.len()
            && entry.kind == kind
            && queries::outline_text(db, file, [entry.name[0], entry.owner_end]) == owner
    })
}

/// What the outline of the shape's own file says it attaches without a value, the constants first; `None` for a file
/// that is read whole.
pub(super) fn shape_unvalued_outlined(db: Db<'_>, shape: Declaration) -> Option<Vec<Declaration>> {
    let file = shape.file(db);
    let owner = queries::declaration_name(db, shape);
    let outline = queries::file_outline(db, file)?;
    let entries = outline.required.iter().map(|&index| &outline.entries[index as usize]);
    let is_owners = |entry: &&OutlineEntry| queries::outline_text(db, file, [entry.name[0], entry.owner_end]) == owner;
    let mut required: Vec<&OutlineEntry> = entries.filter(is_owners).collect();
    required.sort_by_key(|entry| entry.kind == DeclarationKind::Function);
    let declaration = |entry: &OutlineEntry| {
        queries::name_note(db, file, entry.key);
        queries::outline_declaration(db, file, entry)
    };
    Some(required.into_iter().map(declaration).collect())
}

/// `shape_functions`' body: what the shape's own file attaches to it, each with the name `attached_find` takes.
pub(crate) fn shape_functions_build(db: Db<'_>, shape: Declaration) -> Vec<(Declaration, String)> {
    let file: SourceFile = shape.file(db);
    let owner = queries::declaration_name(db, shape);
    let Some(outline) = queries::file_outline(db, file) else {
        let attachments = queries::file_attachments(db, file);
        let of_shape = attachments.of_owner(owner);
        return of_shape.map(|(name, attached)| (attached.declaration, name.to_owned())).collect();
    };
    outlined_of_owner(db, file, &outline, owner, DeclarationKind::Function)
        .map(|entry| {
            let written = queries::outline_text(db, file, [entry.owner_end + 1, entry.name[1]]);
            let name = if entry.operator { operator_name_key(written) } else { written.to_owned() };
            queries::name_note(db, file, entry.key);
            (queries::outline_declaration(db, file, entry), name)
        })
        .collect()
}

/// The constants and types that the shape's own file attaches to it, in source order, each with its name after the `.`.
pub(super) fn shape_constants(db: Db<'_>, shape: Declaration) -> Vec<(Declaration, String)> {
    let file = shape.file(db);
    let owner = queries::declaration_name(db, shape);
    let named = |constant: Declaration| {
        let name = queries::declaration_name(db, constant).strip_prefix(owner)?.strip_prefix('.')?;
        Some((constant, name.to_owned()))
    };
    let Some(outline) = queries::file_outline(db, file) else {
        let names = queries::scope_declarations(db, file);
        let attached = names.attached_to(owner).into_iter();
        let constants = attached.filter(|entry| entry.kind == DeclarationKind::Constant);
        return constants.filter_map(|entry| named(entry.declaration)).collect();
    };
    outlined_of_owner(db, file, &outline, owner, DeclarationKind::Constant)
        .filter_map(|entry| {
            queries::name_note(db, file, entry.key);
            named(queries::outline_declaration(db, file, entry))
        })
        .collect()
}

/// An operator's name without its outer parentheses and spaces, `_[_]=_` of `(_[_] = _)`, so no spelling differs. One
/// space parts two words, `raise _ by _`.
pub(crate) fn operator_name_key(written: &str) -> String {
    let mut key = String::new();
    let mut follows_word = false;
    for part in operator_parts(written) {
        let is_word = !is_symbol(part);
        if follows_word && is_word {
            key.push(' ');
        }
        key.push_str(part);
        follows_word = is_word;
    }
    key
}

/// Whether an operator's name joins its parts with words alone, as `(raise _ by _)` does.
fn is_worded(parts: &[&str]) -> bool {
    parts.len() > 1 && parts.contains(&"_") && !parts.iter().any(|&part| is_symbol(part))
}

fn is_symbol(part: &str) -> bool {
    !part.starts_with(|first: char| first.is_alphanumeric() || first == '_')
}

/// The words, symbols and `_`s of an operator's name between its parentheses.
fn operator_parts(written: &str) -> Vec<&str> {
    let inner = written.trim().strip_prefix('(').and_then(|rest| rest.strip_suffix(')')).unwrap_or(written);
    let mut parts = Vec::new();
    for spaced in inner.split_whitespace() {
        let mut rest = spaced;
        while !rest.is_empty() {
            let of_symbol = is_symbol(rest);
            let end = rest.char_indices().find(|&(index, _)| is_symbol(&rest[index..]) != of_symbol);
            let (part, after) = rest.split_at(end.map_or(rest.len(), |(index, _)| index));
            parts.push(part);
            rest = after;
        }
    }
    parts
}

/// What is wrong with the name of an operator over `operand_count` operands, R-192, `None` for a right one: a form of
/// words that no use reaches, R-270, a name that the language keeps, or another count of operands than it marks.
pub(super) fn operator_name_error(written: &str, operand_count: usize, span: Span) -> Option<Diagnostic> {
    if let Some(error) = form_unreached(written, span) {
        return Some(error);
    }
    let parts = operator_parts(written);
    let is_infix_in = matches!(parts[..], ["_", "in", "_"]);
    let is_kept_infix = matches!(parts[..], ["_", "is" | "and" | "or", "_"]);
    if is_kept_infix || !is_infix_in && !is_name_declarable(&parts) {
        let message = format!("no scope declares `{written}`, whose name the language keeps");
        return Some(Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "the language's own"));
    }
    let marked_count = parts.iter().filter(|&&part| part == "_").count();
    if marked_count == operand_count {
        return None;
    }
    let message = format!("`{written}` marks {marked_count} operands and its function takes {operand_count}");
    Some(Diagnostic::error(Code::ArgumentsInvalid, message).with_primary(span, "each `_` is one parameter"))
}

/// The error of a name of words that no use reaches, R-270, `None` for any other name.
pub(crate) fn form_unreached(written: &str, span: Span) -> Option<Diagnostic> {
    let parts = operator_parts(written);
    let is_infix = matches!(parts[..], ["_", "in" | "is" | "and" | "or", "_"]);
    let is_unreached = is_worded(&parts) && !is_infix && !is_form_reached(&parts);
    is_unreached.then(|| form_unreached_error(written, &parts, span))
}

/// Whether a use reads as a form of words, R-270: it opens at its leading word and takes operands and words by turns, a
/// reserved word only where one goes on with a form.
fn is_form_reached(parts: &[&str]) -> bool {
    parts.iter().enumerate().all(|(index, &part)| {
        let is_operand_place = index % 2 == 1;
        let goes_on = index == 0 || matches!(part, "in" | "else" | "with");
        if is_operand_place { part == "_" } else { part != "_" && (goes_on || !is_keyword(part)) }
    })
}

fn is_keyword(word: &str) -> bool {
    TokenKind::keyword(word.as_bytes()).is_some()
}

/// `form_unreached`'s error, with the forms that work.
fn form_unreached_error(written: &str, parts: &[&str], span: Span) -> Diagnostic {
    let word = parts.iter().copied().find(|&part| part != "_" && !is_keyword(part)).unwrap_or("combine");
    let operands_after = parts.iter().filter(|&&part| part == "_").count().saturating_sub(1);
    let symbol_form = if operands_after == 0 { "(_!)" } else { "(_ <+> _)" };
    let message =
        format!("no use reaches `{written}`: a form opens at its leading word and takes operands and words by turns");
    let worded_form = format!("({word} _{})", " to _".repeat(operands_after));
    Diagnostic::error(Code::OperatorUnknown, message)
        .with_primary(span, "no form of a use")
        .with_help(format!("lead with the word, as `{worded_form}`, or name a symbol, as `{symbol_form}`"))
}

/// Whether a scope may declare an operator of the name, R-192: a form of words behind a word of its own, or one symbol
/// before, behind or between its operands.
fn is_name_declarable(parts: &[&str]) -> bool {
    match *parts {
        [word, ..] if is_worded(parts) => !is_keyword(word),
        ["&" | "*", "_"] => false,
        ["?", "_"] | ["_", "?"] => true,
        [symbol] | [symbol, "_"] | ["_", symbol] | ["_", symbol, "_"] => is_symbol_declarable(symbol),
        _ => false,
    }
}

/// Whether a scope may declare an operator over a symbol, R-192: `std/core`'s, which any scope overloads, `..` and
/// `..=`, or characters of its operators, never a symbol that the language keeps.
fn is_symbol_declarable(symbol: &str) -> bool {
    const CHARACTERS: &str = "+-*/%<>=!&^|~:";
    match symbol {
        ".." | "..=" => true,
        "=" | ":=" | "->" | "//" | "|>" | ":" => false,
        // A `$` stands inside a symbol, never at its ends.
        _ => {
            let inner = symbol.trim_matches('$').len() == symbol.len();
            is_symbol(symbol) && inner && symbol.chars().all(|part| part == '$' || CHARACTERS.contains(part))
        }
    }
}

/// `file_attachments`' body.
pub(crate) fn attachments_build(db: Db<'_>, file: SourceFile) -> Attachments {
    let mut found: Vec<(String, String, Declaration, bool)> = Vec::new();
    let names = queries::scope_declarations(db, file);
    // A type's member has its name, `Counter.doubled`, in the table; an operator has none.
    let attached = |entry: &&NameEntry| {
        let name = names.text_of(entry.name);
        entry.kind == DeclarationKind::Function
            && (name.is_empty() || name.contains('.'))
            && !(entry.expands == Expands::Operator && queries::is_template(db, entry.declaration))
    };
    for entry in names.entries.iter().filter(attached) {
        let Some(syntax) = queries::signature_syntax(db, entry.declaration) else { continue };
        let view = View::new(&syntax);
        let name = view.declaration().and_then(|node| view.slot(node, 0));
        if let Some((owner, name)) = name.and_then(|name| attached_name(&view, name)) {
            found.push((name, owner, entry.declaration, entry.public));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    let mut attachments = Attachments::default();
    for (name, owner, declaration, public) in found {
        let mut push = |pushed: &str| {
            let start = attachments.text.len() as u32;
            attachments.text.push_str(pushed);
            [start, attachments.text.len() as u32]
        };
        let (name, owner) = (push(&name), push(&owner));
        attachments.entries.push(AttachmentEntry { owner, name, attached: Attached { declaration, public } });
    }
    let mut by_owner: Vec<u32> = (0..attachments.entries.len() as u32).collect();
    by_owner.sort_by_key(|&index| attachments.text_of(attachments.entries[index as usize].owner));
    attachments.by_owner = by_owner;
    attachments
}

/// `file_operators`' body.
pub(crate) fn operators_build(db: Db<'_>, file: SourceFile) -> Operators {
    let mut found: Vec<(String, Option<Owner>, Declaration)> = Vec::new();
    let names = queries::scope_declarations(db, file);
    // A function without a name is an operator, whose name is its pattern.
    let unnamed = |entry: &&NameEntry| entry.kind == DeclarationKind::Function && entry.name[0] == entry.name[1];
    for entry in names.entries.iter().filter(unnamed) {
        let Some(syntax) = queries::signature_syntax(db, entry.declaration) else { continue };
        let view = View::new(&syntax);
        let Some(name) = view.declaration().and_then(|node| view.slot(node, 0)) else { continue };
        let symbol = match view.kind(name) {
            NodeKind::Convert => Some(""),
            NodeKind::MemberOperator => operator_written(&view, name),
            _ => None,
        };
        let Some(symbol) = symbol else { continue };
        let spelled = view.slot(name, 0).filter(|&owner| view.kind(owner) == NodeKind::Identifier);
        let owner = spelled.and_then(|owner| owner_named(db, entry.declaration, view.token_text(owner)));
        found.push((symbol.to_owned(), owner, entry.declaration));
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    let mut operators = Operators::default();
    for (symbol, owner, declaration) in found {
        let start = operators.text.len() as u32;
        operators.text.push_str(&symbol);
        let symbol = [start, operators.text.len() as u32];
        operators.entries.push(OperatorEntry { declaration, owner, symbol });
    }
    operators
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use harness::jobs::SimulatedExecutor;
    use harness::sim::{Faults, Platform, Seed};

    use super::*;
    use crate::loader::{Layout, Library, load};
    use crate::outline::outline_read;

    /// An operator of an outlined file is found by the types of its use, so `std/` attaches each to one of its
    /// operands'.
    #[test]
    fn every_operator_of_std_is_attached_to_the_type_of_an_operand() {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        let core = Path::new("/toolchain/language/core.nl");
        for (path, text) in [
            (core, include_str!("../../../../lib/language/core.nl")),
            (Path::new("/toolchain/std/meta.nl"), include_str!("../../../../lib/std/meta.nl")),
        ] {
            platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
        }
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let loaded = load(&platform, &SimulatedExecutor::new(Seed(0)), layout, core, crate::database::shaders_refused);
        let core = loaded.files[0].file;
        assert!(!queries::is_outlined(&loaded.database, core), "the command names the file, so it is read whole");
        let operators = queries::file_operators(&loaded.database, core);
        assert!(operators.entries.len() > 100, "the prelude holds its operators: {}", operators.entries.len());
        for entry in &operators.entries {
            let signature = queries::declaration_signature(&loaded.database, entry.declaration);
            let SignatureKind::Operator(operator) = &signature.kind else { continue };
            if let parameters @ [_, _] = operator.function.parameters.as_slice() {
                assert!(parameters.contains(&operator.owner), "{}: {entry:?}", operators.symbol(entry));
            }
        }
    }

    /// The keys are those of the outline, which hashes a name as it is written, whatever parts a use gives it in.
    #[test]
    fn a_key_of_parts_is_the_key_of_the_whole_name() {
        let core =
            outline_read(include_bytes!("../../../../lib/language/core.nl")).expect("language/core has an outline");
        let text = |range: [u32; 2]| {
            let range = range[0] as usize..range[1] as usize;
            std::str::from_utf8(&include_bytes!("../../../../lib/language/core.nl")[range]).expect("a name is text")
        };
        let mut binary_count = 0;
        for entry in core.entries.iter().filter(|entry| entry.operator && entry.owner_end > entry.name[0]) {
            let owner = text([entry.name[0], entry.owner_end]);
            let name = operator_name_key(text([entry.owner_end + 1, entry.name[1]]));
            assert_eq!(attached_key(owner, [&name, "", ""]), entry.key, "{owner}.({name})");
            if let Some(symbol) = name.strip_prefix('_').and_then(|rest| rest.strip_suffix('_')) {
                assert_eq!(attached_key(owner, ["_", symbol, "_"]), entry.key, "{owner}.({name})");
                binary_count += 1;
            }
        }
        assert!(binary_count > 100, "language/core attaches its binary operators: {binary_count}");
        assert_eq!(attached_key("Row", ["make", "", ""]), name_key([b"Row.make".as_slice()]));
        assert_eq!(attached_key("Row", ["_", "", ""]), name_key([b"Row.(_)".as_slice()]));
        assert_eq!(attached_key("", ["_", "..", "_"]), name_key([b"(_ .. _)".as_slice()]));
    }
}
