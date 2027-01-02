//! `cargo xtask style`: the rules of code style that the sources do not hold everywhere yet, PROJECT_SPEC, Development.
//! `benches/style.toml` has a row for each file and rule with the number of places that break it, which only falls.
//!
//! 1. `sources_list` lists the Rust files git tracks.
//! 2. `source_read` finds the places in one file, `PlaceFinder` in its syntax tree, `tokens_read` in its tokens and
//!    `non_ascii_lines_find` in its text. A file is parsed once, and the files are read on every core.
//! 3. `table_check` fails a file with more places than its row allows, and `table_lowered` gives the rows that a file
//!    with fewer leaves, which `style_run` writes back.
//! 4. `table_raises_find` compares the table with the parent's, so that no change raises a row by hand.

use std::collections::BTreeMap;
use std::fs;
use std::ops::RangeInclusive;
use std::path::Path;

use proc_macro2::{Delimiter, LineColumn, Literal, TokenStream, TokenTree};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};

use crate::change::{Change, NOTHING_LINE, git};
use crate::counts::{jobs_at_once, parallel_map};
use crate::traceability::line_print;
use crate::{Failures, arguments_end, file_read, toml_parse};

const STEP: &str = "style";
const WRITE_FLAG: &str = "--write";
const TABLE_PATH: &str = "benches/style.toml";
const TABLE_HEADER: &str = "\
# How many places of each file still break a rule of code style, held and rewritten by `cargo xtask style`. A row only
# falls, and a file without a row holds the rule: PROJECT_SPEC, Development.
";
const PLACES_SHOWN: usize = 8;

/// `instead` is what the code does instead.
struct Rule {
    name: &'static str,
    instead: &'static str,
}

const COMPOUND_ASSERTS: &str = "compound_asserts";
const ENUM_WILDCARDS: &str = "enum_wildcards";
const INLINE_BOUNDS: &str = "inline_bounds";
const MEMBER_COMMENTS: &str = "member_comments";
const NARROWING_CASTS: &str = "narrowing_casts";
const NON_ASCII: &str = "non_ascii";
const PARAMETERS_OVER_EIGHT: &str = "parameters_over_eight";
const POINTER_SIZES: &str = "pointer_sizes";
const REQUIREMENT_IDS: &str = "requirement_ids";
const VAGUE_NAMES: &str = "vague_names";

const RULES: &[Rule] = &[
    Rule { name: COMPOUND_ASSERTS, instead: "assert each fact on its own" },
    Rule { name: ENUM_WILDCARDS, instead: "name every variant, so that a new one does not compile unseen" },
    Rule { name: INLINE_BOUNDS, instead: "bound a named generic in a `where` clause" },
    Rule { name: MEMBER_COMMENTS, instead: "say it in the member's name, or once at the type" },
    Rule { name: NARROWING_CASTS, instead: "convert with `from` or `try_from`" },
    Rule { name: NON_ASCII, instead: "write ASCII, and an escape in a string" },
    Rule { name: PARAMETERS_OVER_EIGHT, instead: "take a struct with named fields" },
    Rule {
        name: POINTER_SIZES,
        instead: "ask the target, `Target::pointer_bytes`, since some have pointers of 4 bytes",
    },
    Rule { name: REQUIREMENT_IDS, instead: "say what is wrong, since a user knows no requirement" },
    Rule { name: VAGUE_NAMES, instead: "say what happens to what" },
];

/// With `self`, as clippy counts them for `too-many-arguments-threshold`.
const PARAMETERS_MAX: usize = 8;
/// The targets of an `as` that can drop bits of a wider number.
const NARROW_TYPES: &[&str] = &["u8", "i8", "u16", "i16", "u32", "i32", "f16", "f32"];
/// AGENTS.md, Conventions.
const VAGUE_FUNCTION_NAMES: &[&str] = &[
    "enter", "leave", "pass", "node", "step", "chain", "form", "mark", "settle", "rest", "truth", "dispatch", "of",
    "at", "first",
];
const VAGUE_TYPE_NAME: &str = "Body";
/// The one file that writes the size of a pointer as a number.
const TARGETS_PATH: &str = "crates/nya_native/src/target.rs";
/// What the name of a constant that holds a pointer's size says beside `POINTER`, and the variant that is a pointer.
const SIZE_WORDS: &[&str] = &["BYTES", "BITS", "SIZE", "ALIGN"];
const POINTER_WORD: &str = "POINTER";
const POINTER_VARIANT: &str = "Pointer";
const ASSERTION_MACROS: &[&str] = &["assert", "debug_assert"];
/// The variants of the prelude's types, whose other half a `_` does not hide.
const PRELUDE_VARIANTS: &[&str] = &["Some", "None", "Ok", "Err"];
const TEST_DIRECTORY: &str = "tests/";
const COMPILER_DIRECTORY: &str = "crates/";
/// Crates of the compiler's tests, whose text no user reads.
const TEST_CRATES: &[&str] = &["crates/fuzz/", "crates/harness/"];

/// The lines of each place that breaks a rule, by the rule's name.
type Places = BTreeMap<&'static str, Vec<usize>>;
/// The number of places, by rule and file.
type StyleTable = BTreeMap<String, BTreeMap<String, usize>>;

struct SourcePlaces {
    path: String,
    places: Places,
}

// -------------------------------------------------------------------------------------------------------------- style

/// `style [--write] [--parent <sha|none>]`.
pub fn style_run(arguments: &[String]) -> Result<(), Failures> {
    let root = Path::new(".");
    let arguments = Change::from_arguments(STEP, arguments, root)?;
    let is_written = arguments.rest.first().is_some_and(|argument| argument == WRITE_FLAG);
    arguments_end(STEP, &arguments.rest[usize::from(is_written)..])?;

    let sources = sources_read(&sources_list(root)?)?;
    if is_written {
        return table_write(&table_counted(&sources));
    }
    let table = table_parse(&file_read(TABLE_PATH)?)?;
    let mut failures = table_check(&table, &sources);
    let lowered = table_lowered(&table, &sources);
    if lowered != table {
        table_write(&lowered)?;
        line_print(&format!("ci: lowered {TABLE_PATH}, whose rows allowed more than the files hold: commit it"));
    }
    let compared = arguments.change.check(root, &[TABLE_PATH], |before, after, decided| {
        table_raises_find(&table_parse(&before[0])?, &table_parse(&after[0])?, decided).into_result()
    });
    match compared {
        Ok(true) => line_print(NOTHING_LINE),
        Ok(false) => {}
        Err(raises) => failures.lines.extend(raises.lines),
    }
    failures.into_result()
}

fn sources_list(root: &Path) -> Result<Vec<String>, Failures> {
    let listing = git(STEP, &["ls-files", "-z", "--", "*.rs", ":!vendor/"], root)?;
    // One deleted and not yet committed is gone.
    let paths = listing.split('\0').filter(|path| !path.is_empty() && root.join(path).exists());
    Ok(paths.map(str::to_owned).collect())
}

fn sources_read(paths: &[String]) -> Result<Vec<SourcePlaces>, Failures> {
    let read = parallel_map(paths, jobs_at_once(), |path| {
        let places = source_read(path, &file_read(path)?)?;
        Ok(SourcePlaces { path: path.clone(), places })
    });
    read.into_iter().collect()
}

// ------------------------------------------------------------------------------------------------------------ a source

fn source_read(path: &str, text: &str) -> Result<Places, Failures> {
    let failed = |error: String| Failures::one(STEP, path, error);
    let tokens: TokenStream = text.parse().map_err(|error: proc_macro2::LexError| failed(error.to_string()))?;
    let file: syn::File = syn::parse2(tokens.clone()).map_err(|error| failed(error.to_string()))?;

    let mut finder = PlaceFinder::default();
    finder.visit_file(&file);
    if path.starts_with(TEST_DIRECTORY) {
        finder.test_lines.push(0..=usize::MAX);
    }
    let mut reader = TokenReader {
        reaches_user: path.starts_with(COMPILER_DIRECTORY) && !TEST_CRATES.iter().any(|name| path.starts_with(name)),
        test_lines: finder.test_lines,
        places: finder.places,
        test_literals: Vec::new(),
    };
    reader.pointer_sizes_keep(path);
    reader.tokens_read(tokens);
    reader.non_ascii_lines_find(text);
    Ok(reader.places)
}

/// Finds the places that the syntax tree shows, and where the unit tests stand.
#[derive(Default)]
struct PlaceFinder {
    places: Places,
    test_lines: Vec<RangeInclusive<usize>>,
    implements_trait: bool,
    in_parameters: bool,
}

impl PlaceFinder {
    fn place_add(&mut self, rule: &'static str, start: LineColumn) {
        self.places.entry(rule).or_default().push(start.line);
    }

    fn function_name_check(&mut self, name: &syn::Ident) {
        if VAGUE_FUNCTION_NAMES.iter().any(|vague| name == vague) {
            self.place_add(VAGUE_NAMES, name.span().start());
        }
    }

    fn type_name_check(&mut self, name: &syn::Ident) {
        if name == VAGUE_TYPE_NAME {
            self.place_add(VAGUE_NAMES, name.span().start());
        }
    }

    fn member_comment_check(&mut self, attributes: &[syn::Attribute]) {
        let comment = attributes.iter().find(|attribute| attribute.path().is_ident("doc"));
        if let Some(comment) = comment {
            self.place_add(MEMBER_COMMENTS, comment.pound_token.span.start());
        }
    }
}

impl<'ast> Visit<'ast> for PlaceFinder {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if attributes_name_test(&module.attrs)
            && let Some((braces, _)) = &module.content
        {
            self.test_lines.push(module.mod_token.span.start().line..=braces.span.close().end().line);
        }
        visit::visit_item_mod(self, module);
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if attributes_name_test(&function.attrs) {
            let end = function.block.brace_token.span.close().end();
            self.test_lines.push(function.sig.fn_token.span.start().line..=end.line);
        }
        visit::visit_item_fn(self, function);
    }

    /// C gave the functions of its libraries their names and parameters.
    fn visit_item_foreign_mod(&mut self, _: &'ast syn::ItemForeignMod) {}

    fn visit_item_impl(&mut self, implementation: &'ast syn::ItemImpl) {
        let around = std::mem::replace(&mut self.implements_trait, implementation.trait_.is_some());
        visit::visit_item_impl(self, implementation);
        self.implements_trait = around;
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.type_name_check(&item.ident);
        visit::visit_item_struct(self, item);
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.type_name_check(&item.ident);
        visit::visit_item_enum(self, item);
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        self.member_comment_check(&field.attrs);
        visit::visit_field(self, field);
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        self.member_comment_check(&variant.attrs);
        visit::visit_variant(self, variant);
    }

    fn visit_signature(&mut self, signature: &'ast syn::Signature) {
        // A trait's own declaration answers for the name and the parameters its implementations repeat.
        if !self.implements_trait {
            self.function_name_check(&signature.ident);
            if signature.inputs.len() > PARAMETERS_MAX {
                self.place_add(PARAMETERS_OVER_EIGHT, signature.ident.span().start());
            }
        }
        self.visit_generics(&signature.generics);
        let around = std::mem::replace(&mut self.in_parameters, true);
        signature.inputs.iter().for_each(|input| self.visit_fn_arg(input));
        self.in_parameters = around;
        self.visit_return_type(&signature.output);
    }

    fn visit_type_impl_trait(&mut self, bounds: &'ast syn::TypeImplTrait) {
        if self.in_parameters {
            self.place_add(INLINE_BOUNDS, bounds.impl_token.span.start());
        }
        visit::visit_type_impl_trait(self, bounds);
    }

    fn visit_type_param(&mut self, parameter: &'ast syn::TypeParam) {
        if !parameter.bounds.is_empty() {
            self.place_add(INLINE_BOUNDS, parameter.ident.span().start());
        }
        visit::visit_type_param(self, parameter);
    }

    fn visit_item_const(&mut self, constant: &'ast syn::ItemConst) {
        let name = constant.ident.to_string();
        let names = |word: &str| name.split('_').any(|part| part == word);
        if names(POINTER_WORD) && SIZE_WORDS.iter().any(|word| names(word)) && is_number(&constant.expr) {
            self.place_add(POINTER_SIZES, constant.ident.span().start());
        }
        visit::visit_item_const(self, constant);
    }

    fn visit_expr_match(&mut self, expression: &'ast syn::ExprMatch) {
        for arm in expression.arms.iter().filter(|arm| pattern_names_pointer(&arm.pat) && is_number(&arm.body)) {
            self.place_add(POINTER_SIZES, arm.fat_arrow_token.spans[0].start());
        }
        if let Some((last, others)) = expression.arms.split_last()
            && let Some(start) = pattern_matches_all(&last.pat)
            && others.iter().any(|arm| pattern_names_variant(&arm.pat))
        {
            self.place_add(ENUM_WILDCARDS, start);
        }
        visit::visit_expr_match(self, expression);
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        let is_assertion = ASSERTION_MACROS.iter().any(|name| call.path.is_ident(name));
        let arguments = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if is_assertion
            && let Ok(arguments) = arguments.parse2(call.tokens.clone())
            && let Some(syn::Expr::Binary(condition)) = arguments.first()
            && let syn::BinOp::And(operator) = &condition.op
        {
            self.place_add(COMPOUND_ASSERTS, operator.spans[0].start());
        }
        visit::visit_macro(self, call);
    }
}

/// `#[cfg(test)]`, or `test` among other conditions.
fn attributes_name_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let syn::Meta::List(list) = &attribute.meta else { return false };
        let condition = list.tokens.to_string();
        let mut words = condition.split(|character: char| !character.is_alphanumeric() && character != '_');
        list.path.is_ident("cfg") && words.any(|word| word == "test") && !condition.contains("not")
    })
}

/// Where a pattern stands that takes whatever is left: `_`, or a name bound to it.
fn pattern_matches_all(pattern: &syn::Pat) -> Option<LineColumn> {
    if let syn::Pat::Wild(wildcard) = pattern {
        return Some(wildcard.underscore_token.span.start());
    }
    let syn::Pat::Ident(name) = pattern else { return None };
    let is_binding = name.subpat.is_none() && !name_is_variant(&name.ident) && !is_constant(&name.ident);
    is_binding.then(|| name.ident.span().start())
}

fn pattern_names_variant(pattern: &syn::Pat) -> bool {
    let path_names_variant = |path: &syn::Path| {
        let is_own = |name: &syn::Ident| !PRELUDE_VARIANTS.iter().any(|known| name == known);
        path.segments.last().is_some_and(|last| name_is_variant(&last.ident) && is_own(&last.ident))
    };
    if let syn::Pat::Or(alternatives) = pattern {
        return alternatives.cases.iter().any(pattern_names_variant);
    }
    if let syn::Pat::Guard(guarded) = pattern {
        return pattern_names_variant(&guarded.pat);
    }
    if let syn::Pat::Reference(reference) = pattern {
        return pattern_names_variant(&reference.pat);
    }
    if let syn::Pat::Paren(parentheses) = pattern {
        return pattern_names_variant(&parentheses.pat);
    }
    if let syn::Pat::Ident(name) = pattern {
        return match &name.subpat {
            Some((_, inner)) => pattern_names_variant(inner),
            None => path_names_variant(&name.ident.clone().into()),
        };
    }
    if let syn::Pat::Path(path) = pattern {
        return path_names_variant(&path.path);
    }
    if let syn::Pat::TupleStruct(variant) = pattern {
        return path_names_variant(&variant.path);
    }
    let syn::Pat::Struct(variant) = pattern else { return false };
    path_names_variant(&variant.path)
}

/// `Kind::Pointer`, alone or among others.
fn pattern_names_pointer(pattern: &syn::Pat) -> bool {
    if let syn::Pat::Or(alternatives) = pattern {
        return alternatives.cases.iter().any(pattern_names_pointer);
    }
    let syn::Pat::Path(path) = pattern else { return false };
    path.path.segments.last().is_some_and(|last| last.ident == POINTER_VARIANT)
}

/// A number written out, other than the 0 and 1 no pointer's size is.
fn is_number(expression: &syn::Expr) -> bool {
    let syn::Expr::Lit(literal) = expression else { return false };
    let syn::Lit::Int(number) = &literal.lit else { return false };
    !matches!(number.base10_digits(), "0" | "1")
}

/// `Name`, and neither a binding's `name` nor a constant's `NAME`.
fn name_is_variant(name: &syn::Ident) -> bool {
    name.to_string().starts_with(|first: char| first.is_ascii_uppercase()) && !is_constant(name)
}

fn is_constant(name: &syn::Ident) -> bool {
    let name = name.to_string();
    name.len() > 1 && name.chars().all(|character| character.is_ascii_uppercase() || !character.is_ascii_alphabetic())
}

/// Finds the places that only the tokens show, those inside a macro's arguments among them.
struct TokenReader {
    reaches_user: bool,
    test_lines: Vec<RangeInclusive<usize>>,
    places: Places,
    test_literals: Vec<RangeInclusive<LineColumn>>,
}

impl TokenReader {
    /// Leaves the sizes of pointers that the compiler's own code writes: a test names the target it checks.
    fn pointer_sizes_keep(&mut self, path: &str) {
        let is_compiler = path.starts_with(COMPILER_DIRECTORY) && path != TARGETS_PATH;
        let Some(mut lines) = self.places.remove(POINTER_SIZES).filter(|_| is_compiler) else { return };
        lines.retain(|&line| !self.in_test(line));
        if !lines.is_empty() {
            self.places.insert(POINTER_SIZES, lines);
        }
    }

    fn tokens_read(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                if !is_comment(group) {
                    self.tokens_read(group.stream());
                }
            } else if let TokenTree::Literal(literal) = token {
                self.literal_read(literal);
            } else if let TokenTree::Ident(word) = token
                && word == "as"
                && let Some(TokenTree::Ident(target)) = tokens.get(index + 1)
                && NARROW_TYPES.iter().any(|narrow| target == narrow)
            {
                self.places.entry(NARROWING_CASTS).or_default().push(word.span().start().line);
            }
        }
    }

    fn literal_read(&mut self, literal: &Literal) {
        let start = literal.span().start();
        if self.in_test(start.line) {
            self.test_literals.push(start..=literal.span().end());
        } else if self.reaches_user && names_requirement(&literal.to_string()) {
            self.places.entry(REQUIREMENT_IDS).or_default().push(start.line);
        }
    }

    fn in_test(&self, line: usize) -> bool {
        self.test_lines.iter().any(|lines| lines.contains(&line))
    }

    /// The data of a test may hold any character.
    fn non_ascii_lines_find(&mut self, text: &str) {
        for (index, line) in text.lines().enumerate() {
            let is_data = |column: usize| {
                let place = LineColumn { line: index + 1, column };
                self.test_literals.iter().any(|literal| literal.contains(&place))
            };
            let mut characters = line.chars().enumerate();
            if characters.any(|(column, character)| !character.is_ascii() && !is_data(column)) {
                self.places.entry(NON_ASCII).or_default().push(index + 1);
            }
        }
    }
}

/// `[doc = "..."]`, which a doc comment is among the tokens.
fn is_comment(group: &proc_macro2::Group) -> bool {
    let is_doc = |token: TokenTree| matches!(token, TokenTree::Ident(name) if name == "doc");
    group.delimiter() == Delimiter::Bracket && group.stream().into_iter().next().is_some_and(is_doc)
}

/// `R-` and three digits.
fn names_requirement(text: &str) -> bool {
    text.match_indices("R-").any(|(start, prefix)| {
        let digits = text.as_bytes().get(start + prefix.len()..start + prefix.len() + 3);
        digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_digit))
    })
}

// ----------------------------------------------------------------------------------------------------------- the table

fn table_parse(text: &str) -> Result<StyleTable, Failures> {
    let mut table = StyleTable::new();
    for (rule, rows) in toml_parse(TABLE_PATH, text)? {
        for (path, count) in rows.as_table().into_iter().flatten() {
            let count = count.as_integer().and_then(|count| usize::try_from(count).ok());
            let count = count.ok_or_else(|| Failures::one(STEP, TABLE_PATH, format!("{path:?} has no count")))?;
            table.entry(rule.clone()).or_default().insert(path.clone(), count);
        }
    }
    Ok(table)
}

fn table_write(table: &StyleTable) -> Result<(), Failures> {
    let mut text = TABLE_HEADER.to_owned();
    for (rule, rows) in table.iter().filter(|(_, rows)| !rows.is_empty()) {
        text.push_str(&format!("\n[{rule}]\n"));
        rows.iter().for_each(|(path, count)| text.push_str(&format!("{path:?} = {count}\n")));
    }
    fs::write(TABLE_PATH, text).map_err(|error| Failures::one(STEP, TABLE_PATH, error))
}

/// The table that allows what the sources hold today.
fn table_counted(sources: &[SourcePlaces]) -> StyleTable {
    let mut table = StyleTable::new();
    for source in sources {
        for (rule, lines) in &source.places {
            table.entry((*rule).to_owned()).or_default().insert(source.path.clone(), lines.len());
        }
    }
    table
}

fn table_check(table: &StyleTable, sources: &[SourcePlaces]) -> Failures {
    let mut failures = Failures::default();
    // Only here: the parent's table may hold a rule that the change takes out.
    for rule in table.keys().filter(|rule| !RULES.iter().any(|known| known.name == **rule)) {
        failures.push(STEP, TABLE_PATH, format!("[{rule}] is no rule of cargo xtask style"));
    }
    for source in sources {
        for rule in RULES {
            let Some(lines) = source.places.get(rule.name) else { continue };
            let allowed = table.get(rule.name).and_then(|rows| rows.get(&source.path)).copied().unwrap_or(0);
            if lines.len() <= allowed {
                continue;
            }
            let shown: Vec<String> = lines.iter().take(PLACES_SHOWN).map(usize::to_string).collect();
            let more = if lines.len() > PLACES_SHOWN { " and more" } else { "" };
            let message = format!(
                "breaks {} in {} places, over {allowed}, at line {}{more}: {}",
                rule.name,
                lines.len(),
                shown.join(", "),
                rule.instead
            );
            failures.push(STEP, &source.path, message);
        }
    }
    failures
}

/// The table with each row at what its file holds, where that is less. A file that is gone leaves no row.
fn table_lowered(table: &StyleTable, sources: &[SourcePlaces]) -> StyleTable {
    let counted = table_counted(sources);
    let mut lowered = StyleTable::new();
    for (rule, rows) in table {
        for (path, allowed) in rows {
            if let Some(count) = counted.get(rule).and_then(|counts| counts.get(path)) {
                lowered.entry(rule.clone()).or_default().insert(path.clone(), *count.min(allowed));
            }
        }
    }
    lowered
}

/// The rows the change raises. Code that moves into a file without a row may take its places along, as long as the rule
/// is broken no more often over all. A dated Decisions entry that names the rule allows both.
fn table_raises_find(before: &StyleTable, after: &StyleTable, decided: &dyn Fn(&str) -> bool) -> Failures {
    let mut failures = Failures::default();
    // The change that brings the table has nothing to be compared with.
    if before.is_empty() {
        return failures;
    }
    let none = BTreeMap::new();
    for (rule, rows) in after.iter().filter(|(rule, _)| !decided(rule)) {
        let rows_before = before.get(rule).unwrap_or(&none);
        for (path, count) in rows {
            if let Some(allowed) = rows_before.get(path).filter(|allowed| count > allowed) {
                failures.push(STEP, path, format!("has its row under {rule} raised from {allowed} to {count}"));
            }
        }
        let total: usize = rows.values().sum();
        let total_before: usize = rows_before.values().sum();
        if total > total_before {
            failures.push(STEP, TABLE_PATH, format!("allows {rule} {total} times, over {total_before} before"));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(path: &str, text: &str) -> Places {
        source_read(path, text).unwrap_or_else(|failures| panic!("the source reads: {:?}", failures.lines))
    }

    fn table(rows: &[(&str, &str, usize)]) -> StyleTable {
        let mut table = StyleTable::new();
        for (rule, path, count) in rows {
            table.entry((*rule).to_owned()).or_default().insert((*path).to_owned(), *count);
        }
        table
    }

    #[test]
    fn each_rule_finds_what_breaks_it() {
        for (rule, broken) in [
            (COMPOUND_ASSERTS, "fn hold() { assert!(a && b, \"x\"); }"),
            (COMPOUND_ASSERTS, "fn hold() { debug_assert!(a && b); }"),
            (ENUM_WILDCARDS, "fn hold() { match kind { Kind::A => 1, _ => 2 } }"),
            (ENUM_WILDCARDS, "fn hold() { match kind { Less | Equal => 1, other => 2 } }"),
            (ENUM_WILDCARDS, "fn hold() { match kind { Kind::A(x) if x => 1, &Kind::B { .. } => 3, _ => 2 } }"),
            (INLINE_BOUNDS, "fn hold(run: &impl Fn()) {}"),
            (INLINE_BOUNDS, "fn hold<Item: Copy>() {}"),
            (INLINE_BOUNDS, "impl<Item: Copy> List<Item> {}"),
            (MEMBER_COMMENTS, "struct List {\n    /// How many.\n    count: u32,\n}"),
            (MEMBER_COMMENTS, "enum Kind {\n    /// The first.\n    A,\n}"),
            (NARROWING_CASTS, "fn hold() { let small = wide as u32; }"),
            (NARROWING_CASTS, "fn hold() { assert_eq!(wide as i32, 1); }"),
            (NON_ASCII, "// caf\u{e9}\nfn hold() {}"),
            (NON_ASCII, "const NAME: &str = \"caf\u{e9}\";"),
            (PARAMETERS_OVER_EIGHT, "impl List { fn hold(&self, a: T, b: T, c: T, d: T, e: T, f: T, g: T, h: T) {} }"),
            (POINTER_SIZES, "const POINTER_BYTES: u32 = 8;"),
            (POINTER_SIZES, "const FUNCTION_POINTER_ALIGN: u32 = 8;"),
            (POINTER_SIZES, "fn hold() { match class { Class::Pointer => 64, Class::U8 => 8 } }"),
            (POINTER_SIZES, "fn hold() { match class { Class::U64 | Class::Pointer => 8, Class::U8 => 1 } }"),
            (REQUIREMENT_IDS, "fn hold() { print(\"breaks R-123\"); }"),
            (VAGUE_NAMES, "impl List { fn enter(&self) {} }"),
            (VAGUE_NAMES, "struct Body;"),
        ] {
            let found = places("crates/cli/src/a.rs", broken);
            assert_eq!(
                found.iter().map(|(name, lines)| (*name, lines.len())).collect::<Vec<_>>(),
                [(rule, 1)],
                "{broken}"
            );
        }
    }

    #[test]
    fn code_that_keeps_the_rules_has_no_places() {
        for (path, kept) in [
            ("crates/cli/src/a.rs", "fn hold() { assert!(a); assert!(b || c && d); }"),
            ("crates/cli/src/a.rs", "fn hold() { match count { 1 => 1, u32::MAX => 3, _ => 2 } }"),
            ("crates/cli/src/a.rs", "fn hold() { match found { Some(1) => 1, _ => 2 } }"),
            ("crates/cli/src/a.rs", "fn hold() { match kind { Kind::A => 1, _ if late => 2, Kind::B => 3 } }"),
            ("crates/cli/src/a.rs", "fn hold<Item>(item: Item) -> impl Fn() where Item: Copy {}"),
            ("crates/cli/src/a.rs", "/// How many, R-123.\nstruct List { count: u32 }"),
            ("crates/cli/src/a.rs", "fn hold() { let wide = small as u64; }"),
            ("crates/cli/src/a.rs", "const POINTER_BYTES: u32 = TARGET.pointer_bytes();"),
            ("crates/cli/src/a.rs", "const POINTERS_MAX: u32 = 8;"),
            ("crates/cli/src/a.rs", "fn hold() { match class { Class::Pointer => 0, Class::U64 => 8 } }"),
            ("crates/cli/src/a.rs", "#[cfg(test)]\nmod tests {\n    const POINTER_BYTES: u32 = 8;\n}"),
            (TARGETS_PATH, "const POINTER_BYTES_MAX: usize = 8;"),
            ("crates/cli/src/a.rs", "impl List { fn hold(&self, a: T, b: T, c: T, d: T, e: T, f: T, g: T) {} }"),
            (
                "crates/cli/src/a.rs",
                "impl Reader for List { fn first(a: T, b: T, c: T, d: T, e: T, f: T, g: T, h: T, i: T) {} }",
            ),
            (
                "crates/cli/src/a.rs",
                "unsafe extern \"C\" { fn step(a: T, b: T, c: T, d: T, e: T, f: T, g: T, h: T, i: T); }",
            ),
            ("crates/cli/src/a.rs", "#[cfg(test)]\nmod tests {\n    const NAME: &str = \"caf\u{e9}, R-123\";\n}"),
            ("tests/cli/a.rs", "const NAME: &str = \"\nR-123 caf\u{e9}\";"),
            ("crates/fuzz/src/a.rs", "const NAME: &str = \"R-123\";"),
        ] {
            assert_eq!(places(path, kept), Places::new(), "{kept}");
        }
    }

    #[test]
    fn a_tests_comment_is_ascii_like_any_other() {
        assert_eq!(places("tests/a.rs", "/// caf\u{e9}\nfn hold() {}"), Places::from([(NON_ASCII, vec![1])]));
    }

    #[test]
    fn table_check_fails_a_file_over_its_row_and_lowers_one_under_it() {
        let text = "fn hold() { a as u8; b as u8 }\nfn keep() { c as u8 }";
        let sources = [SourcePlaces { path: "a.rs".to_owned(), places: places("a.rs", text) }];
        let expected = "ci: FAIL style a.rs breaks narrowing_casts in 3 places, over 2, at line 1, 1, 2: convert with \
                        `from` or `try_from`";
        assert_eq!(table_check(&table(&[(NARROWING_CASTS, "a.rs", 2)]), &sources).lines, [expected]);
        assert_eq!(table_check(&StyleTable::new(), &sources).lines.len(), 1);

        let counted = table_counted(&sources);
        assert_eq!(counted, table(&[(NARROWING_CASTS, "a.rs", 3)]));
        assert!(table_check(&counted, &sources).lines.is_empty());
        let loose = table(&[(NARROWING_CASTS, "a.rs", 5), (NARROWING_CASTS, "gone.rs", 1), (NON_ASCII, "a.rs", 1)]);
        assert_eq!(table_lowered(&loose, &sources), counted);
        let tight = table(&[(NARROWING_CASTS, "a.rs", 1)]);
        assert_eq!(table_lowered(&tight, &sources), tight, "a row over which its file goes is not raised");
    }

    #[test]
    fn table_raises_find_fails_a_raised_row_and_a_raised_total() {
        let before = table(&[(NARROWING_CASTS, "a.rs", 3), (NARROWING_CASTS, "b.rs", 1)]);
        let raises =
            |rows: &[(&str, &str, usize)], decided: bool| table_raises_find(&before, &table(rows), &|_| decided).lines;
        let raised = [(NARROWING_CASTS, "a.rs", 2), (NARROWING_CASTS, "b.rs", 2)];
        assert_eq!(
            raises(&raised, false),
            ["ci: FAIL style b.rs has its row under narrowing_casts raised from 1 to 2"]
        );
        assert!(raises(&raised, true).is_empty());
        let moved = [(NARROWING_CASTS, "a.rs", 1), (NARROWING_CASTS, "b.rs", 1), (NARROWING_CASTS, "new.rs", 2)];
        assert!(raises(&moved, false).is_empty());
        let added = [(NARROWING_CASTS, "a.rs", 3), (NARROWING_CASTS, "b.rs", 1), (NARROWING_CASTS, "new.rs", 1)];
        let total = "ci: FAIL style benches/style.toml allows narrowing_casts 5 times, over 4 before";
        assert_eq!(raises(&added, false), [total]);
        assert!(table_raises_find(&StyleTable::new(), &before, &|_| false).lines.is_empty());
    }

    /// A rule that is renamed or removed leaves its rows in the parent's table.
    #[test]
    fn a_rule_that_only_the_parents_table_holds_is_no_failure() {
        let Ok(before) = table_parse("[no_such_rule]\n\"a.rs\" = 2\n[non_ascii]\n\"a.rs\" = 1\n") else {
            panic!("the parent's table parses")
        };
        let kept = table(&[(NON_ASCII, "a.rs", 1)]);
        assert!(table_raises_find(&before, &kept, &|_| false).lines.is_empty());
        let raised = table(&[(NON_ASCII, "a.rs", 2)]);
        assert_eq!(table_raises_find(&before, &raised, &|_| false).lines.len(), 2, "the other rules still hold");
    }

    #[test]
    fn the_table_holds_known_rules_alone_and_agents_names_the_vague_words() {
        let unknown = "ci: FAIL style benches/style.toml [no_such_rule] is no rule of cargo xtask style";
        assert_eq!(table_check(&table(&[("no_such_rule", "a.rs", 1)]), &[]).lines, [unknown]);
        assert!(table_parse("[non_ascii]\n\"a.rs\" = -1\n").is_err());
        let agents = include_str!("../../AGENTS.md");
        for word in VAGUE_FUNCTION_NAMES.iter().chain([&VAGUE_TYPE_NAME]) {
            assert!(agents.contains(&format!("`{word}`")), "{word}");
        }
    }
}
