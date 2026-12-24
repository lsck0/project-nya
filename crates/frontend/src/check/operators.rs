//! A file's operator and conversion declarations, R-044, R-269, indexed for the choice of an operator use, and its
//! attached functions, R-185. Those of an outlined file of `std/` are in no index: a use looks its own up by name, so
//! none is read before a program names it.

use std::hash::{Hash as _, Hasher as _};

use super::generics::attached_name;
use super::names::{member_table, type_members};
use super::scopes::import_scope;
use super::{
    Db, OperatorSignature, Owner, SignatureKind, Type, View, declaration_name, name_lost, prelude, program_files,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Expands, NameEntry, Program, ScopeTarget, SourceFile, name_text,
};
use crate::outline::name_key;

/// An operator declaration of a file, `T.(_ + _)` or `T.(_)`, for the checker's overload choice: its symbol and
/// parameter types as ranges of `Operators::text` and `Operators::types`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OperatorEntry {
    pub declaration: Declaration,
    pub owner: Type,
    pub result: Type,
    symbol: [u32; 2],
    parameters: [u32; 2],
}
const _: () = assert!(size_of::<OperatorEntry>() == 28);

/// Every operator declaration of one file, in source order, and an index by key, a binary operator's symbol and operand
/// types, a conversion's target and source, so the checker finds an operator use's candidates by binary search.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operators {
    pub entries: Vec<OperatorEntry>,
    /// The symbols, one after another.
    text: String,
    /// The parameter types, one list after another.
    types: Vec<Type>,
    /// Each entry's key hash and index, sorted, so the entries of one key come in source order.
    keys: Vec<(u64, u32)>,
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
}

/// The operators `symbol` over `left` and `right`, with an empty symbol the conversions into `left` from `right`, or
/// with a prefix one, `-_`, those over the operand given as both, and whether a syntax error could have lost one. They
/// stand in `std/core` for the scalars and in the scope of each declared type, R-044, a pointer's its pointee's; a
/// foreign scope's operators are P2's, R-192, R-222.
pub(super) fn operators_find(db: Db<'_>, symbol: &str, left: Type, right: Type) -> (OperatorMatches, bool) {
    let declaring = |mut operand: Type| {
        while let Some((pointee, _)) = operand.pointee(db) {
            operand = pointee;
        }
        operand.as_declared(db).map(|(declaration, _)| declaration.file(db))
    };
    let mut found = OperatorMatches::default();
    let mut files: Vec<SourceFile> = Vec::with_capacity(3);
    for file in [prelude(db), declaring(left), declaring(right)].into_iter().flatten() {
        if files.contains(&file) {
            continue;
        }
        files.push(file);
        if queries::is_outlined(db, file) {
            continue;
        }
        let matches = queries::file_operators(db, file).find(symbol, left, right);
        found.count += matches.count;
        found.first = found.first.or(matches.first);
    }
    outlined_operators_add(db, &files, symbol, left, right, &mut found);
    let lost = found.count == 0 && files.iter().any(|&file| name_lost(db, file, "_"));
    (found, lost)
}

/// The operators of the key that an outlined one of `files` attaches to a type of either operand.
fn outlined_operators_add(
    db: Db<'_>,
    files: &[SourceFile],
    symbol: &str,
    left: Type,
    right: Type,
    found: &mut OperatorMatches,
) {
    let name = match symbol {
        "" => "_".to_owned(),
        prefix if prefix.ends_with('_') => prefix.to_owned(),
        symbol => format!("_{symbol}_"),
    };
    let owner = left.owner(db);
    // A conversion is its target's.
    let other = Some(right.owner(db)).filter(|other| !symbol.is_empty() && *other != owner);
    for owner in [Some(owner), other].into_iter().flatten().filter(|owner| !owner.is_empty()) {
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key(&owner, &name));
        for attached in outlined.iter().filter(|attached| files.contains(&attached.declaration.file(db))) {
            let signature = queries::declaration_signature(db, attached.declaration);
            found.mistaken |= signature.is_mistaken();
            let SignatureKind::Operator(OperatorSignature { owner, function, .. }) = &signature.kind else { continue };
            if operand_types(*owner, &function.parameters) == (left, right) {
                found.add(attached.declaration, function.result);
            }
        }
    }
}

/// The hash of an operator's key; a conversion's symbol is empty, its operands its target and source.
fn operator_key(symbol: &str, first: Type, second: Type) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    (symbol, first, second).hash(&mut hasher);
    hasher.finish()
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
    pub fn symbol(&self, entry: &OperatorEntry) -> &str {
        &self.text[entry.symbol[0] as usize..entry.symbol[1] as usize]
    }

    pub fn parameters(&self, entry: &OperatorEntry) -> &[Type] {
        &self.types[entry.parameters[0] as usize..entry.parameters[1] as usize]
    }

    fn key(&self, entry: &OperatorEntry) -> (Type, Type) {
        operand_types(entry.owner, self.parameters(entry))
    }

    /// The operators of `symbol` over the types `operand_types` gives, in source order.
    fn of_key(&self, symbol: &str, operands: (Type, Type)) -> impl Iterator<Item = &OperatorEntry> {
        let key = operator_key(symbol, operands.0, operands.1);
        let start = self.keys.partition_point(|&(hash, _)| hash < key);
        let run = self.keys[start..].iter().take_while(move |&&(hash, _)| hash == key);
        run.map(|&(_, index)| &self.entries[index as usize])
            .filter(move |entry| self.symbol(entry) == symbol && self.key(entry) == operands)
    }

    /// The operators and conversions of the file no use tells from one declared there with the symbol, the owner and
    /// the types given, itself among them, R-186, in source order.
    pub fn alike(
        &self,
        symbol: &str,
        owner: Type,
        parameters: &[Type],
        result: Type,
    ) -> impl Iterator<Item = &OperatorEntry> {
        self.of_key(symbol, operand_types(owner, parameters))
            .filter(move |entry| (entry.owner, entry.result, self.parameters(entry)) == (owner, result, parameters))
    }

    /// The operators `symbol` over `left` and `right`, with an empty symbol the conversions into `left` from `right`,
    /// or with a prefix one, `-_`, those over the operand given as both; a duplicate counts with the first, since its
    /// own error is the only one, R-186.
    pub fn find(&self, symbol: &str, left: Type, right: Type) -> OperatorMatches {
        let mut matches = OperatorMatches::default();
        for entry in self.of_key(symbol, (left, right)) {
            let mut alike = self.alike(symbol, entry.owner, self.parameters(entry), entry.result);
            if alike.next().is_some_and(|first| first.declaration != entry.declaration) {
                continue;
            }
            matches.add(entry.declaration, entry.result);
        }
        matches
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
}

/// The key of what `owner.name` finds in an outline: a member's name is a word, an operator's stands in parentheses.
fn attached_key(owner: &str, name: &str) -> u64 {
    let is_word = name != "_" && name.bytes().all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
    let dot = if owner.is_empty() { "" } else { "." };
    let [open, close] = if is_word { ["", ""] } else { ["(", ")"] };
    name_key([owner, dot, open, name, close].map(str::as_bytes))
}

/// The functions `owner.name`, a free operator's owner empty, that a call in `around` finds, R-222: those of the scope
/// declaring the owner, `std/core` for a scalar and a free operator, which win over the ones `around` attaches. One of a
/// scope that `around` imports is P2's.
pub(super) fn attached_find(db: Db<'_>, around: SourceFile, owner: Owner, name: &str) -> Vec<Attached> {
    let seen = |file: SourceFile| {
        let attached = attached_in(db, &[file], owner, name).into_iter();
        attached.filter(|entry| entry.public || entry.declaration.file(db) == around).collect::<Vec<Attached>>()
    };
    let declaring = match owner {
        Owner::Declared(declared) => Some(declared.file(db)),
        Owner::Scalar(_) | Owner::Free => prelude(db),
    };
    if let Owner::Declared(declared) = owner
        && declared.owner(db).is_some()
    {
        // A type of a body has its members in the body, whose operators are P2's.
        return body_attached(db, declared, name);
    }
    let own = declaring.map(seen).unwrap_or_default();
    if !own.is_empty() || declaring == Some(around) {
        return own;
    }
    let foreign = seen(around);
    if foreign.is_empty() {
        let imports = &queries::file_head(db, around).imports;
        let imported = imports.iter().filter_map(|(path, _)| match import_scope(db, path)? {
            ScopeTarget::File(file) => Some(file),
            ScopeTarget::Directory(_) => None,
        });
        if imported.into_iter().any(|file| !seen(file).is_empty()) {
            harness::not_supported("P2");
        }
    }
    foreign
}

/// The functions `owner.name` of a type that a function's body declares, which stand in the same block.
fn body_attached(db: Db<'_>, owner: Declaration, name: &str) -> Vec<Attached> {
    let Ok(positions) = type_members(db, owner, name, &|alias| Some(queries::alias_target(db, alias))) else {
        return Vec::new();
    };
    let table = member_table(db, owner, name);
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
        let signature = queries::declaration_signature(db, attached.declaration);
        match &signature.kind {
            SignatureKind::Attached(found) => found.owner == owner,
            _ => spelled == written && signature.is_mistaken(),
        }
    };
    let mut found = Vec::new();
    for &file in files.iter().filter(|&&file| !queries::is_outlined(db, file)) {
        let attachments = queries::file_attachments(db, file);
        let named = attachments.find(name).filter(|&(spelled, attached)| is_owners(spelled, attached));
        found.extend(named.map(|(_, attached)| attached));
    }
    let outlined = queries::outlined_attached(db, Program::get(db), attached_key(&written, name));
    let named = outlined.iter().copied().filter(|attached| files.contains(&attached.declaration.file(db)));
    found.extend(named.filter(|&attached| is_owners(&written, attached)));
    found
}

/// The functions that the files read whole attach to any type under `name`.
pub(super) fn attached_named(db: Db<'_>, name: &str) -> Vec<Declaration> {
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
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key(owner, LITERAL_HOOK));
        return outlined.iter().any(|attached| attached.declaration.file(db) == file);
    }
    queries::file_attachments(db, file).find(LITERAL_HOOK).any(|(spelled, _)| spelled == owner)
}

/// The type operators `type.(...)` of `std/core` under a name, R-034.
pub(super) fn type_operators(db: Db<'_>, core: SourceFile, name: &str) -> Vec<Declaration> {
    if queries::is_outlined(db, core) {
        let outlined = queries::outlined_attached(db, Program::get(db), attached_key("type", name));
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

/// `shape_functions`' body: what the shape's own file attaches to it, each with the name `attached_find` takes.
pub(crate) fn shape_functions_build(db: Db<'_>, shape: Declaration) -> Vec<(Declaration, String)> {
    let file: SourceFile = shape.file(db);
    let owner = queries::declaration_name(db, shape);
    let Some(outline) = queries::file_outline(db, file) else {
        let attachments = queries::file_attachments(db, file);
        let of_shape = attachments.entries.iter().filter(|entry| attachments.text_of(entry.owner) == owner);
        return of_shape
            .map(|entry| (entry.attached.declaration, attachments.text_of(entry.name).to_owned()))
            .collect();
    };
    let of_shape = outline.entries.iter().filter(|entry| {
        (entry.owner_end - entry.name[0]) as usize == owner.len()
            && entry.kind == DeclarationKind::Function
            && queries::outline_text(db, file, [entry.name[0], entry.owner_end]) == owner
    });
    of_shape
        .map(|entry| {
            let written = queries::outline_text(db, file, [entry.owner_end + 1, entry.name[1]]);
            let name = if entry.operator { operator_name_key(written) } else { written.to_owned() };
            queries::name_note(db, file, entry.key);
            (queries::outline_declaration(db, file, entry), name)
        })
        .collect()
}

/// An operator's name without its outer parentheses and spaces, `_[_]=_` of `(_[_] = _)`, so no spelling differs.
pub(super) fn operator_name_key(written: &str) -> String {
    let inner = written.trim().strip_prefix('(').and_then(|rest| rest.strip_suffix(')')).unwrap_or(written);
    inner.split_whitespace().collect()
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
    attachments
}

/// Every operator declaration of a file, in source order.
pub(crate) fn operators_build(db: Db<'_>, file: SourceFile) -> Operators {
    let mut operators = Operators::default();
    let names = queries::scope_declarations(db, file);
    // A function without a name is an operator, whose name is its pattern.
    let unnamed = |entry: &&NameEntry| entry.kind == DeclarationKind::Function && entry.name[0] == entry.name[1];
    for entry in names.entries.iter().filter(unnamed) {
        let signature = queries::declaration_signature(db, entry.declaration);
        let SignatureKind::Operator(operator) = &signature.kind else { continue };
        let symbol = name_text(db, operator.operator);
        let symbol_start = operators.text.len() as u32;
        operators.text.push_str(symbol);
        let parameters_start = operators.types.len() as u32;
        operators.types.extend_from_slice(&operator.function.parameters);
        operators.entries.push(OperatorEntry {
            declaration: entry.declaration,
            owner: operator.owner,
            result: operator.function.result,
            symbol: [symbol_start, operators.text.len() as u32],
            parameters: [parameters_start, operators.types.len() as u32],
        });
    }
    let mut keys: Vec<(u64, u32)> = operators
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let (first, second) = operators.key(entry);
            (operator_key(operators.symbol(entry), first, second), index as u32)
        })
        .collect();
    keys.sort_unstable();
    operators.keys = keys;
    operators
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use harness::jobs::SimulatedExecutor;
    use harness::sim::{Faults, Platform, Seed};

    use super::*;
    use crate::loader::{Layout, load};

    /// An operator of an outlined file is found by the types of its use, so `std/` attaches each to one of its
    /// operands'.
    #[test]
    fn every_operator_of_std_is_attached_to_the_type_of_an_operand() {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        let core = Path::new("/toolchain/std/core.nl");
        for (path, text) in [
            (core, include_str!("../../../../std/core.nl")),
            (Path::new("/toolchain/std/meta.nl"), include_str!("../../../../std/meta.nl")),
        ] {
            platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
        }
        let layout = Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") };
        let loaded = load(&platform, &SimulatedExecutor::new(Seed(0)), layout, core);
        let core = loaded.files[0].file;
        assert!(!queries::is_outlined(&loaded.database, core), "the command names the file, so it is read whole");
        let operators = queries::file_operators(&loaded.database, core);
        assert!(operators.entries.len() > 100, "std/core read whole holds its operators: {}", operators.entries.len());
        for entry in operators.entries.iter().filter(|entry| operators.parameters(entry).len() == 2) {
            assert!(operators.parameters(entry).contains(&entry.owner), "{}: {entry:?}", operators.symbol(entry));
        }
    }
}
