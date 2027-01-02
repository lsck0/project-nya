//! Renaming a declaration, a field or a local with every use of it, R-005. A rename that would leave a use behind or
//! change what another name means is refused with the reason, never done in part.
//!
//! 1. `name_renamable` finds what stands at the place. `declaration_written` takes the one of its meanings whose name
//!    is written there, `name_origin` follows the patterns that hand the name on back to where it is given, and what
//!    has no name of its own to change is refused. `implicit_use_check` refuses what files use without an import.
//! 2. `new_name_check` refuses a new name that is none, that has a meaning of its own, or that is written where the old
//!    one is seen.
//! 3. `renamed_places` gives the places, through every pattern that hands the name on; an alias with a name of its own
//!    keeps that.
//! 4. `overload_check` refuses when a place means another function of the same name too.
//! 5. `imported_name_check` refuses a new name written in another file that names the declaration without a `.`.
//! 6. `unresolved_place` refuses when the old name stands somewhere the checker gave it no meaning.
//! 7. `kept_name` finds the places whose short form names two things, which are written in full, since one of the two
//!    keeps its name.

use std::ops::Range;
use std::slice;

use crate::check::{self, ENTRY_NAME, Implementation, SignatureKind};
use crate::completion::is_written_name;
use crate::database::{Database, Declaration, DeclarationKind, ScopeTarget, SourceFile, name_text, supported};
use crate::editor::{is_public, shown_place};
use crate::lang;
use crate::query::{self, Location, Name, Target, TargetAnswer, supported_at};
use crate::syntax::{TokenIndex, TokenKind, Tokens, tokens_scan_into};

/// What a place would rename: the target with its name as declared, and the bytes of the name at the place.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Renamable {
    pub target: Target,
    pub name: String,
    pub location: Location,
}

/// The name at `offset` of a file when it can be renamed, `None` where no name stands, and the reason where it cannot.
/// One that needs a form of a later phase says where that stands.
pub fn name_renamable(database: &Database, file: SourceFile, offset: u32) -> Result<Option<Renamable>, String> {
    let asked = || Location { file, start: offset, end: offset };
    answered_at(database, asked, || renamable_find(database, file, offset))
}

/// The answer of `work`, or the form of a later phase that it meets, which stands at `place`, as the reason. What
/// `work` asks in parts says itself where the part that met one stands.
fn answered_at<Place, Work, Answer>(database: &Database, place: Place, work: Work) -> Result<Answer, String>
where
    Place: FnOnce() -> Location,
    Work: FnOnce() -> Result<Answer, String>,
{
    supported_at(place, work).unwrap_or_else(|form| Err(form.reason(database)))
}

fn renamable_find(database: &Database, file: SourceFile, offset: u32) -> Result<Option<Renamable>, String> {
    let Some(named) = query::target_at(database, file, offset) else {
        return no_meaning_reason(database, file, offset).map_or(Ok(None), Err);
    };
    if let Target::Scope(_) = named.target {
        return Err(SCOPE_REASON.to_owned());
    }
    let target = match declaration_written(database, named) {
        Some(declaration) => Target::Declaration(name_origin(database, declaration)?),
        None => named.target,
    };
    let name = query::target_name(database, target);
    let Some(declared) = query::definition(database, target) else {
        return Err(format!("where `{name}` is declared is not known"));
    };
    if let Target::Declaration(declaration) = target {
        own_name_check(database, declaration, &name)?;
    }
    if let Target::Field { owner, index } = target
        && check::tagged_field_declaration(database, owner, index as usize).is_some()
    {
        return Err(format!("`{name}` is the field of a context that a struct's tag names, in a text or by its type"));
    }
    let path = database.path(declared.file);
    if !path.starts_with(&database.layout().project) {
        return Err(format!("`{name}` is declared outside the project, in `{}`", path.display()));
    }
    implicit_use_check(database, target, &name)?;
    Ok(Some(Renamable { target, name, location: named.location }))
}

/// Whether the name at `offset` of a file is a local's, which no other file can use.
pub fn is_of_local(database: &Database, file: SourceFile, offset: u32) -> bool {
    let named = query::name_at(database, file, offset);
    named.is_some_and(|named| matches!(named.target, Target::Local { .. }))
}

const SCOPE_REASON: &str = "a scope takes its name from its file, which is renamed on disk";

/// Why the name at `offset`, to which the checker gave no meaning, cannot be renamed; `None` where no name stands.
fn no_meaning_reason(database: &Database, file: SourceFile, offset: u32) -> Option<String> {
    let text = database.text(file).bytes();
    database.syntax_tree(file, |tree| {
        let tokens = &tree.tokens;
        let mut names = (0..tokens.count()).map(TokenIndex).filter(|&it| tokens.kind(it) == TokenKind::Identifier);
        let token = names.find(|&token| tokens.range(token).contains(&offset))?;
        if offset < scope_line_end(tokens) {
            return Some(SCOPE_REASON.to_owned());
        }
        let name = String::from_utf8_lossy(tokens.text(token, text));
        let bytes = tokens.range(token);
        let place = Location { file, start: bytes.start, end: bytes.end };
        if is_enum_value(database, &name, place) {
            return Some(enum_value_reason(database, &name, place));
        }
        Some(format!("what `{name}` means here is not known"))
    })
}

/// The word that every enum is declared with.
const ENUM_WORD: &str = "enum";

/// Whether a name without a meaning is that of an enum's value: it stands behind a `.`, or in the enum itself, and an
/// enum of the program has a value of that name. The checker records no use of one yet. Of a file that holds both the
/// name and an enum the search reads the summary, and then the types alone, since reading the syntax of every
/// declaration would take most of a rename's time.
fn is_enum_value(database: &Database, name: &str, place: Location) -> bool {
    let is_behind_dot = database.text(place.file).bytes()[..place.start as usize].ends_with(b".");
    let files = if is_behind_dot { database.files() } else { slice::from_ref(&place.file) };
    let mut files = files.iter().filter(|&&file| {
        let text = database.text(file).bytes();
        query::holds(text, name) && query::holds(text, ENUM_WORD)
    });
    let has_value = |declaration| {
        // The value of an enum that waits for a later phase is not known, and the name keeps the reason it had.
        supported(|| check::has_enum_value(database, declaration, name)).unwrap_or(false)
    };
    let is_value_of = |declaration: Declaration| {
        has_value(declaration)
            && (is_behind_dot || declaration_name_places(database, declaration, name).contains(&place))
    };
    files.any(|&file| {
        let summary = database.file_summary(file);
        let declared = summary.entries.iter().zip(&summary.declarations);
        let mut types = declared.filter(|(entry, _)| entry.kind == DeclarationKind::Type);
        types.any(|(_, &declaration)| is_value_of(declaration))
    })
}

fn enum_value_reason(database: &Database, name: &str, place: Location) -> String {
    let at = shown_place(database, place);
    format!("`{name}` at {at} is an enum's value, and no rename follows those yet")
}

/// The declaration whose name a place writes, an alias rather than what it names; `None` for a field or a local.
fn declaration_written(database: &Database, place: TargetAnswer) -> Option<Declaration> {
    let Target::Declaration(_) = place.target else { return None };
    declared_at(database, place.location).or_else(|| named_at(database, place.location).next())
}

/// The declaration that a place declares.
fn declared_at(database: &Database, place: Location) -> Option<Declaration> {
    query::names_at(database, place).filter(|name| name.declares).find_map(|name| as_declaration(name.target))
}

/// The declarations whose name a place writes as a use: an alias alone, not what it names too, or each overload.
fn named_at(database: &Database, place: Location) -> impl Iterator<Item = Declaration> {
    let used = move || {
        let names = query::names_at(database, place).filter(|name| !name.declares);
        names.filter_map(|name| as_declaration(name.target))
    };
    let alias = used().find(|&named| check::declaration_kind(database, named) == Some(DeclarationKind::Alias));
    used().filter(move |&named| alias.is_none_or(|alias| alias == named))
}

fn as_declaration(target: Target) -> Option<Declaration> {
    let Target::Declaration(declaration) = target else { return None };
    Some(declaration)
}

/// Where the name of `declaration` is given: `const .{ twice } := scope "shapes";` hands on the name that `shapes`
/// gives, which may be handed on there too. The name of a file's scope is given by the pattern, since the file keeps
/// its own. Refused where a pattern's name finds nothing.
fn name_origin(database: &Database, declaration: Declaration) -> Result<Declaration, String> {
    let mut origin = declaration;
    let mut passed = Vec::new();
    while !passed.contains(&origin) && check::is_brought_by_name(database, origin) {
        passed.push(origin);
        let Some(place) = query::definition(database, Target::Declaration(origin)) else { break };
        if is_brought_from_nowhere(database, place) {
            let name = query::target_name(database, Target::Declaration(origin));
            return Err(unresolved_reason(database, &name, place));
        }
        let Some(named) = named_at(database, place).next() else { break };
        origin = named;
    }
    Ok(origin)
}

/// Whether a place is a name of a scope pattern that finds nothing in the scope.
fn is_brought_from_nowhere(database: &Database, place: Location) -> bool {
    let Some(declared) = declared_at(database, place) else { return false };
    check::is_brought_by_name(database, declared)
        && named_at(database, place).next().is_none()
        && query::scope_named(database, declared).is_none()
}

fn unresolved_reason(database: &Database, name: &str, place: Location) -> String {
    let at = shown_place(database, place);
    format!("what `{name}` means at {at} is not known, so it could be left behind")
}

/// Refuses a declaration whose name is an operator's, an attached function's, a C function's or the program's entry.
fn own_name_check(database: &Database, declaration: Declaration, name: &str) -> Result<(), String> {
    if name.ends_with(')') {
        return Err(format!("`{name}` is an operator, not a name"));
    }
    if !is_written_name(name) {
        return Err(format!("`{name}` is attached to a type, and no rename follows the uses of that yet"));
    }
    let SignatureKind::Function(function) = &database.declaration_signature(declaration).kind else { return Ok(()) };
    if let Implementation::CImport { symbol, .. } = function.implementation
        && name_text(database, symbol) == name
    {
        return Err(format!("`{name}` is the C function's own name; state it as the import's symbol first"));
    }
    if name == ENTRY_NAME && is_function_of_file(database, declaration) {
        return Err(format!("a program starts with its root file's `{name}`, which is found by that name"));
    }
    Ok(())
}

/// Refuses what `language/core` gives every file, and `std/meta` every template, R-258, R-268: a use of it needs no
/// import, so no search from the declaring file finds the programs that hold one. A field is given with each value of
/// its type, and a public function may hand out one of a type that is not public or of another file.
fn implicit_use_check(database: &Database, target: Target, name: &str) -> Result<(), String> {
    let (Target::Declaration(declaration) | Target::Field { owner: declaration, .. }) = target else { return Ok(()) };
    let mut outermost = declaration;
    while let Some(around) = outermost.owner(database) {
        outermost = around;
    }
    if !matches!(target, Target::Field { .. }) && !is_public(database, outermost) {
        return Ok(());
    }
    let file = outermost.file(database);
    let scope = if check::prelude(database) == Some(file) {
        "`language/core`, which every file sees".to_owned()
    } else if check::is_meta(database, file) {
        "`std/meta`, which every template sees".to_owned()
    } else if is_imported_by_prelude(database, file) {
        format!("`{}`, which `language/core` can hand to every file", database.path(file).display())
    } else {
        return Ok(());
    };
    Err(format!("`{name}` is declared in {scope} without an import, and no rename looks into every program"))
}

/// Whether the imports of `language/core`, or those of what it imports, lead to a file.
fn is_imported_by_prelude(database: &Database, file: SourceFile) -> bool {
    let mut reached: Vec<SourceFile> = check::prelude(database).into_iter().collect();
    let mut read = 0;
    while let Some(&importer) = reached.get(read) {
        read += 1;
        for (path, _) in database.file_head(importer).imports {
            let imported = match check::import_scope(database, &path) {
                Some(ScopeTarget::File(imported)) => vec![imported],
                Some(ScopeTarget::Directory(directory)) => {
                    let is_below = |&&file: &&SourceFile| database.path(file).starts_with(directory.path(database));
                    database.files().iter().filter(is_below).copied().collect()
                }
                None => Vec::new(),
            };
            let new: Vec<SourceFile> = imported.into_iter().filter(|imported| !reached.contains(imported)).collect();
            reached.extend(new);
        }
    }
    reached.contains(&file)
}

/// Whether a declaration is a function that no other declaration holds, as the one a program starts with is.
fn is_function_of_file(database: &Database, declaration: Declaration) -> bool {
    let is_function = matches!(database.declaration_signature(declaration).kind, SignatureKind::Function(_));
    is_function && declaration.owner(database).is_none()
}

/// The text that a rename writes in place of the bytes of a location.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Replacement {
    pub location: Location,
    pub text: String,
}
const _: () = assert!(size_of::<Replacement>() == 40);

/// What the rename of a name that `name_renamable` found writes, the declaration's place first, or the reason why it is
/// refused. The database holds every file of the project.
pub fn rename_replacements(
    database: &Database,
    renamed: &Renamable,
    new_name: &str,
) -> Result<Vec<Replacement>, String> {
    let _span = harness::probe!("rename.replacements");
    answered_at(database, || renamed.location, || replacements_find(database, renamed, new_name))
}

fn replacements_find(database: &Database, renamed: &Renamable, new_name: &str) -> Result<Vec<Replacement>, String> {
    if new_name == renamed.name {
        return Ok(Vec::new());
    }
    new_name_check(database, renamed, new_name)?;
    let places = renamed_places(database, renamed.target)?;
    overload_check(database, renamed, &places)?;
    imported_name_check(database, &places, new_name)?;
    if let Some(unresolved) = unresolved_place(database, renamed)? {
        if is_enum_value(database, &renamed.name, unresolved) {
            return Err(enum_value_reason(database, &renamed.name, unresolved));
        }
        return Err(unresolved_reason(database, &renamed.name, unresolved));
    }
    let replacements = places.into_iter().map(|location| {
        let text = match kept_name(database, renamed, location) {
            KeptName::None => new_name.to_owned(),
            KeptName::Value => format!("{new_name} = {}", renamed.name),
            KeptName::Field => format!("{} = {new_name}", renamed.name),
            KeptName::File => format!("{} as {new_name}", renamed.name),
        };
        Replacement { location, text }
    });
    Ok(replacements.collect())
}

/// Refuses a new name that is not one, that every file has a meaning for, that makes a function the program's entry, or
/// that is written where the old one is seen.
fn new_name_check(database: &Database, renamed: &Renamable, new_name: &str) -> Result<(), String> {
    let target = renamed.target;
    let starts_as_name = !new_name.starts_with(|first: char| first.is_ascii_digit());
    if !starts_as_name || !is_written_name(new_name) || TokenKind::KEYWORD_TEXTS.contains(&new_name) {
        return Err(format!("`{new_name}` is not a name"));
    }
    let is_field = matches!(target, Target::Field { .. });
    if !is_field && lang::is_type_name(new_name) {
        return Err(format!("`{new_name}` is one of the language's own types"));
    }
    let prelude = check::prelude(database).filter(|_| !is_field);
    if prelude.is_some_and(|prelude| declared_place(database, prelude, new_name).is_some()) {
        return Err(format!("`{new_name}` is declared in `language/core`, which every file sees"));
    }
    if new_name == ENTRY_NAME && as_declaration(target).is_some_and(|named| is_function_of_file(database, named)) {
        let name = &renamed.name;
        return Err(format!("a program starts with its root file's `{ENTRY_NAME}`, which `{name}` would become"));
    }
    let written = match target {
        Target::Scope(_) => None,
        Target::Declaration(declaration) => name_in_file(database, declaration.file(database), new_name),
        Target::Field { owner, .. } => name_of_member(database, owner, new_name),
        Target::Local { function, .. } => name_around_local(database, function, new_name),
    };
    written.map_or(Ok(()), |place| Err(written_reason(database, new_name, place)))
}

fn written_reason(database: &Database, new_name: &str, place: Location) -> String {
    let at = shown_place(database, place);
    format!("`{new_name}` is written at {at} already, and one of the two could come to mean the other")
}

fn name_in_file(database: &Database, file: SourceFile, name: &str) -> Option<Location> {
    let mut search = NameSearch::default();
    search.file_add(database, file, name);
    search.found.first().copied()
}

/// Where a struct writes `name`, or any file attaches a function of that name to it, which its field would hide, R-185.
fn name_of_member(database: &Database, owner: Declaration, name: &str) -> Option<Location> {
    if let Some(place) = declaration_name_places(database, owner, name).first() {
        return Some(*place);
    }
    let attached = check::attached_anywhere(database, owner, name)?;
    query::definition(database, Target::Declaration(attached))
}

/// Where `name` is written in the function of a local or in one around it, whose constants the local would shadow,
/// R-210, or where the file declares it.
fn name_around_local(database: &Database, function: Declaration, name: &str) -> Option<Location> {
    let mut outermost = function;
    while let Some(around) = outermost.owner(database) {
        outermost = around;
    }
    if let Some(place) = declaration_name_places(database, outermost, name).first() {
        return Some(*place);
    }
    declared_place(database, function.file(database), name)
}

/// Where a file's scope declares `name`.
fn declared_place(database: &Database, file: SourceFile, name: &str) -> Option<Location> {
    let summary = database.file_summary(file);
    let declared = summary.entries.iter().position(|entry| summary.text_of(entry.name) == name)?;
    query::definition(database, Target::Declaration(summary.declarations[declared]))
}

/// The places a rename changes, the declaration's first.
fn renamed_places(database: &Database, target: Target) -> Result<Vec<Location>, String> {
    match target {
        Target::Local { function, .. } => Ok(local_places(database, function, target)),
        Target::Declaration(origin) => declaration_places(database, origin),
        Target::Field { .. } | Target::Scope(_) => {
            let mut places: Vec<Location> = query::definition(database, target).into_iter().collect();
            places.extend(references(database, target)?);
            Ok(places)
        }
    }
}

/// Every use of `target`, or the form of a later phase that may hide one.
fn references(database: &Database, target: Target) -> Result<Vec<Location>, String> {
    query::references_or_form(database, target).map_err(|form| form.reason(database))
}

/// Where the name that `origin` gives is written: there, at each place that names it, and so on for each pattern among
/// those that hands it on. A place that names an alias with a name of its own writes that, even where the two are one
/// text, `const twice := shapes.twice;`.
fn declaration_places(database: &Database, origin: Declaration) -> Result<Vec<Location>, String> {
    let mut places: Vec<Location> = query::definition(database, Target::Declaration(origin)).into_iter().collect();
    let mut of_name = vec![origin];
    let mut read = 0;
    while let Some(&declaration) = of_name.get(read) {
        read += 1;
        // A pattern in `language/core` that hands the name on gives every file its new one.
        implicit_use_check(database, Target::Declaration(declaration), &check::written_as(database, declaration))?;
        for place in references(database, Target::Declaration(declaration))? {
            if !named_at(database, place).any(|named| named == declaration) {
                continue;
            }
            places.push(place);
            let handed_on = declared_at(database, place).filter(|declared| !of_name.contains(declared));
            of_name.extend(handed_on);
        }
    }
    Ok(places)
}

/// Every place of a local in its function. Each pattern of a `case` declares it, R-212, and the names of `let pattern
/// := value else` are declared once for the arm and once for the block, two locals of one place.
fn local_places(database: &Database, function: Declaration, target: Target) -> Vec<Location> {
    let Some(start) = database.declaration_start(function) else { return Vec::new() };
    let names = database.declaration_names(function);
    names.whole_require();
    let declaring: Vec<&Name> = names.names.iter().filter(|name| name.declares).collect();
    let mut locals = vec![target];
    let mut read = 0;
    while let Some(&local) = locals.get(read) {
        read += 1;
        for name in declaring.iter().filter(|name| name.target == local) {
            let beside = declaring.iter().filter(|other| other.start == name.start && other.end == name.end);
            for other in beside {
                if !locals.contains(&other.target) {
                    locals.push(other.target);
                }
            }
        }
    }
    let file = function.file(database);
    let written = names.names.iter().filter(|name| locals.contains(&name.target));
    let mut places: Vec<Location> =
        written.map(|name| Location { file, start: start + name.start, end: start + name.end }).collect();
    places.dedup();
    places
}

/// Refuses to rename one of the overloads that a scope pattern or an alias brings by their one name, R-021.
fn overload_check(database: &Database, renamed: &Renamable, places: &[Location]) -> Result<(), String> {
    let is_of_name = |&named: &Declaration| {
        *query::target_name_bytes(database, Target::Declaration(named)) == *renamed.name.as_bytes()
    };
    let is_named = |place: Location, named: &Declaration| {
        is_of_name(named) && !is_set_at(database, Target::Declaration(*named), place)
    };
    let names_several =
        |&&place: &&Location| named_at(database, place).filter(|named| is_named(place, named)).nth(1).is_some();
    let Some(&place) = places.iter().find(names_several) else { return Ok(()) };
    let at = shown_place(database, place);
    Err(format!("`{}` at {at} names every overload of it, and only one would be renamed", renamed.name))
}

/// Refuses a new name that another file writes already, where that file names the declaration without a `.`, as a scope
/// pattern lets it, R-212. The first of `places` is the declaration's own.
fn imported_name_check(database: &Database, places: &[Location], new_name: &str) -> Result<(), String> {
    let Some(declared) = places.first() else { return Ok(()) };
    let mut checked = declared.file;
    for place in places.iter().filter(|place| place.file != declared.file) {
        let before = &database.text(place.file).bytes()[..place.start as usize];
        if before.ends_with(b".") || place.file == checked {
            continue;
        }
        checked = place.file;
        if let Some(written) = name_in_file(database, place.file, new_name) {
            return Err(written_reason(database, new_name, written));
        }
    }
    Ok(())
}

/// The first place where the old name is written, a use of the renamed thing could stand and the checker resolved
/// nothing: in a file that does not parse, in an expression in error, or in what a later phase checks. A local is used
/// in its function alone, and no file outside the project names what the project declares.
fn unresolved_place(database: &Database, renamed: &Renamable) -> Result<Option<Location>, String> {
    let project = &database.layout().project;
    let places: Vec<Location> = match renamed.target {
        Target::Local { function, .. } => declaration_name_places(database, function, &renamed.name),
        Target::Declaration(_) | Target::Field { .. } | Target::Scope(_) => {
            let files = database.files().iter().filter(|&&file| database.path(file).starts_with(project));
            let mut search = NameSearch::default();
            files.for_each(|&file| search.file_add(database, file, &renamed.name));
            search.found
        }
    };
    for place in places {
        let is_unresolved = || {
            Ok(query::name_at(database, place.file, place.start).is_none() || is_brought_from_nowhere(database, place))
        };
        if answered_at(database, || place, is_unresolved)? {
            return Ok(Some(place));
        }
    }
    Ok(None)
}

/// What keeps the old name at a place that names two things in one word: the value a field is set from, the field a
/// renamed value sets, or the file a pattern brings.
enum KeptName {
    None,
    Value,
    Field,
    File,
}

/// Whether a place that names a target sets it from a value: a struct's field, or a parameter of a scope line that an
/// import in another file sets, R-229.
fn is_set_at(database: &Database, target: Target, place: Location) -> bool {
    match target {
        Target::Field { .. } => true,
        Target::Declaration(declaration) => {
            declaration.file(database) != place.file && check::is_parameter_of_scope(database, declaration)
        }
        Target::Local { .. } | Target::Scope(_) => false,
    }
}

/// What keeps the old name at a place. The short form `.{ width }` of a literal names a field and what it is set from;
/// the one that keeps its name needs the long form, `.{ <field> = <value> }`, R-117. So does a file that a scope
/// pattern brings, `.{ shapes as <name> }`, R-212. A pattern over a struct has that form too and comes with P6, until
/// when `whole_require` ends a rename that meets one.
fn kept_name(database: &Database, renamed: &Renamable, location: Location) -> KeptName {
    let is_set = |target| is_set_at(database, target, location);
    let is_both = query::names_at(database, location).any(|other| {
        is_set(other.target) != is_set(renamed.target)
            && *query::target_name_bytes(database, other.target) == *renamed.name.as_bytes()
    });
    if is_both && is_set(renamed.target) {
        KeptName::Value
    } else if is_both {
        KeptName::Field
    } else if is_file_brought(database, renamed.target, location) {
        KeptName::File
    } else {
        KeptName::None
    }
}

/// Whether a place is the pattern that brings a file's scope under the renamed name, `const .{ shapes } := scope
/// "geo";`.
fn is_file_brought(database: &Database, renamed: Target, place: Location) -> bool {
    let Target::Declaration(origin) = renamed else { return false };
    declared_at(database, place) == Some(origin) && check::is_brought_by_name(database, origin)
}

/// Where a declaration writes `name`.
fn declaration_name_places(database: &Database, declaration: Declaration, name: &str) -> Vec<Location> {
    let Some(at) = database.declaration_start(declaration) else { return Vec::new() };
    let Some(syntax) = database.declaration_syntax(declaration) else { return Vec::new() };
    let file = declaration.file(database);
    let written = name_tokens(&syntax.tree.tokens, &syntax.source, name);
    written.map(|bytes| Location { file, start: at + bytes.start, end: at + bytes.end }).collect()
}

/// Where files write a name, and the buffer their tokens are read into one after the other.
#[derive(Default)]
struct NameSearch {
    tokens: Tokens,
    found: Vec<Location>,
}

impl NameSearch {
    /// Adds where a file writes `name` below its scope line, without a look at the tokens of one whose text does not
    /// hold it.
    fn file_add(&mut self, database: &Database, file: SourceFile, name: &str) {
        let text = database.text(file).bytes();
        if !query::holds(text, name) {
            return;
        }
        let Self { tokens, found } = self;
        tokens_scan_into(text, tokens);
        let below = scope_line_end(tokens);
        let written = name_tokens(tokens, text, name).filter(|bytes| bytes.start >= below);
        found.extend(written.map(|bytes| Location { file, start: bytes.start, end: bytes.end }));
    }
}

/// Where the path of the scope line at the top of a file ends, `scope shapes;`, which names the file; 0 without one.
fn scope_line_end(tokens: &Tokens) -> u32 {
    let mut written = (0..tokens.count()).map(TokenIndex).filter(|&token| !tokens.kind(token).is_trivia());
    let Some(first) = written.next().filter(|&token| tokens.kind(token) == TokenKind::Scope) else { return 0 };
    let is_of_path = |token: &TokenIndex| matches!(tokens.kind(*token), TokenKind::Identifier | TokenKind::Dot);
    let last = written.take_while(is_of_path).last().unwrap_or(first);
    tokens.range(last).end
}

/// The bytes of each identifier `name` among a text's tokens.
fn name_tokens<'text>(tokens: &'text Tokens, source: &'text [u8], name: &str) -> impl Iterator<Item = Range<u32>> {
    let is_name = move |&token: &TokenIndex| {
        tokens.kind(token) == TokenKind::Identifier && tokens.text(token, source) == name.as_bytes()
    };
    (0..tokens.count()).map(TokenIndex).filter(is_name).map(|token| tokens.range(token))
}
