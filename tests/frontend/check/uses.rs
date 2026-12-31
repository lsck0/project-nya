//! Overloaded calls and operators in a body: the function each use takes, how its operands pass, and its one error with
//! the candidates, R-186, R-192, R-282.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::check::{CheckedBody, Expression, instance_symbol};
use frontend::database::{Database, SourceText};
use frontend::loader::{Layout, Library, load};
use fuzz::checkout::SHADER_COMPILER;
use harness::jobs::SimulatedExecutor;
use harness::sim::Seed;

use super::super::check::{
    LIBRARY_PATH, MAIN, SOURCE_PATH, check_run, codes_and_lines, platform_with_std, project_check,
};

const PRICE: &str = "scope main;\n\nconst Price := struct {\n    cents: u32;\n};\n\n\
    @precedence(.add) const Price.(_ <+> _) := fn(left: *Price, right: Price) -> Price {\n    return right;\n};\n\n\
    @precedence(.add) const (_ <+> _) := fn(count: u32, price: Price) -> Price {\n    return price;\n};\n\n\
    const Price.scale := fn(price: Price, by: u32) -> Price {\n    return price;\n};\n\n\
    const Price.clear := fn(price: *mut Price) {};\n\n";

const ATTACHED: &str = "main.Price.(_ <+> _)(*main.Price, main.Price) -> main.Price";
const FREE: &str = "main.(_ <+> _)(u32, main.Price) -> main.Price";
const SCALE: &str = "main.Price.scale(main.Price, u32) -> main.Price";

/// A database of the scopes that `source`, the project's one file, reaches.
pub(super) fn database_of(source: &str) -> Database {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(SOURCE_PATH), SHADER_COMPILER).database
}

/// The body of the function `name` and the symbols of the functions it calls, in the order it names them.
pub(super) fn body_named(database: &Database, name: &str) -> (Arc<CheckedBody>, Vec<String>) {
    let file = database.file(Path::new(SOURCE_PATH)).expect("the file is held");
    let summary = database.file_summary(file);
    let declaration = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
    let body = database.body_check(*declaration.expect("the name is declared"));
    let callees = body.callees.iter().map(|&callee| instance_symbol(database, callee)).collect();
    (body, callees)
}

/// `body_named` of `f`, which checks clean.
pub(super) fn body_of(source: &str) -> (Arc<CheckedBody>, Vec<String>) {
    let (body, callees) = body_named(&database_of(source), "f");
    assert!(body.diagnostics.is_empty(), "{source}\n{:?}", body.diagnostics);
    assert!(body.is_clean(), "{source}");
    (body, callees)
}

/// `PRICE` and a function `f`.
fn priced(parameters: &str, statements: &str) -> String {
    format!("{PRICE}const f := fn({parameters}) {{\n{statements}}};\n")
}

/// An error: its code, the source under its primary span and under each other one.
pub(super) struct Located {
    pub(super) code: String,
    pub(super) primary: String,
    pub(super) others: Vec<String>,
    pub(super) message: String,
}

/// The errors of a program.
pub(super) fn errors_of(source: &str) -> Vec<Located> {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code == 0, diagnostics.is_empty(), "{source}\n{diagnostics:?}");
    let located = |diagnostic: &serde_json::Value| {
        let spans = diagnostic["spans"].as_array().cloned().unwrap_or_default();
        let texts = |primary: bool| {
            let found = spans.iter().filter(|span| span["primary"].as_bool() == Some(primary));
            found.map(|span| span["text"].as_str().unwrap_or_default().to_owned()).collect::<Vec<String>>()
        };
        Located {
            code: diagnostic["code"].as_str().unwrap_or_default().to_owned(),
            primary: texts(true).pop().unwrap_or_default(),
            others: texts(false),
            message: diagnostic["message"].as_str().unwrap_or_default().to_owned(),
        }
    };
    diagnostics.iter().map(located).collect()
}

/// The one error of a program.
pub(super) fn error_of(source: &str) -> Located {
    let mut errors = errors_of(source);
    let found: Vec<&String> = errors.iter().map(|error| &error.message).collect();
    assert_eq!(errors.len(), 1, "{source}\n{found:?}");
    errors.remove(0)
}

/// The code and the primary source of each error of `declarations` beside a struct `A` and a function of `parameters`
/// and `statements`.
pub(super) fn located(declarations: &str, parameters: &str, statements: &str) -> Vec<(String, String)> {
    errors_of(&beside_struct(declarations, parameters, statements))
        .into_iter()
        .map(|error| (error.code, error.primary))
        .collect()
}

pub(super) fn beside_struct(declarations: &str, parameters: &str, statements: &str) -> String {
    format!(
        "scope main;\n\nconst A := struct {{\n    x: u32;\n}};\n\n{declarations}\n\n\
         const f := fn({parameters}) {{\n    {statements}\n}};\n"
    )
}

pub(super) fn one(code: &str, primary: &str) -> Vec<(String, String)> {
    vec![(code.to_owned(), primary.to_owned())]
}

/// The choice among overloads by the type a place wants, R-282, which the one-pass checker ended as not supported: every
/// test that holds what stands beside such a choice asks for it first.
pub(super) fn assert_choice_waits_for_its_place() {
    let two = function("w", "a: u8", Returns { result: "u8", value: "a" })
        + &function("w", "a: u8", Returns { result: "u16", value: "1" });
    assert_eq!(located(&two, "", "let r: u16 = w(1);"), []);
}

/// The type a test function returns and the expression it returns.
#[derive(Clone, Copy)]
pub(super) struct Returns<'text> {
    pub(super) result: &'text str,
    pub(super) value: &'text str,
}

/// A function `name` of `parameters` that returns `returns.value` as a `returns.result`.
pub(super) fn function(name: &str, parameters: &str, returns: Returns<'_>) -> String {
    let Returns { result, value } = returns;
    format!("const {name} := fn({parameters}) -> {result} {{\n    return {value};\n}};\n")
}

// ----------------------------------------------------------------------------------------------- what a use may mean

#[test]
fn an_operator_is_found_attached_to_its_operands_or_free() {
    let (body, callees) = body_of(&priced("price: Price", "    let both := (3 <+> price) <+> price;\n"));
    assert_eq!(callees, [FREE, ATTACHED], "3 takes the free one's `u32`");
    let addressed = body.expressions.iter().filter(|expression| matches!(expression, Expression::Address(_))).count();
    assert_eq!(addressed, 1, "the first operand passes by the address of a temporary, R-185");
    assert!(body.locals.iter().all(|local| !local.addressed), "no local's address is taken");
    let (body, _) = body_of(&priced("price: Price", "    let both := price <+> price;\n"));
    assert!(body.locals[0].addressed, "`price` is a place, whose own address passes");
}

#[test]
fn an_attached_function_is_called_on_its_receiver_and_through_its_type() {
    assert_choice_waits_for_its_place();
    let source = "    let first := pointer.scale(small).scale(2);\n    let second := Price.scale(price, small);\n";
    let (body, callees) = body_of(&priced("pointer: *Price, price: Price, small: u8", source));
    assert_eq!(callees, [SCALE]);
    let calls = body.expressions.iter().filter(|expression| matches!(expression, Expression::Call { .. })).count();
    assert_eq!(calls, 3);
}

#[test]
fn a_writing_receiver_is_declared_mutable() {
    assert_choice_waits_for_its_place();
    body_of(&priced("price: Price", "    let mut copy := price;\n    copy.clear();\n"));
    body_of(&priced("price: *mut Price", "    price.clear();\n"));
    let error = error_of(&priced("price: Price", "    price.clear();\n"));
    assert_eq!((error.code.as_str(), error.message.as_str()), ("N0034", "`price` must be `let mut`"));
    assert_eq!(error.others, [""; 0], "the value, never the candidates, R-282");
}

#[test]
fn an_operator_no_operand_fits_names_the_ones_its_operands_bring() {
    let error = error_of(&priced("price: Price, flag: b8", "    let wrong := price <+> flag;\n"));
    assert_eq!((error.code.as_str(), error.primary.as_str()), ("N0015", "<+>"));
    assert_eq!(error.message, "no operator `<+>` takes `Price` and `b8`");
    let mut named = error.others;
    named.sort_unstable();
    assert_eq!(named, ["(_ <+> _)", "Price.(_ <+> _)"]);
}

#[test]
fn scalar_operands_that_never_join_are_refused_by_type_and_never_for_a_missing_place() {
    let declared = "const A.size := fn(a: *A) -> u16 {\n    return 1;\n};\nconst A.size := fn(a: A) -> A {\n    return a;\n};\n\
        @precedence(.add) const (_ <+> _) := fn(left: s32, right: *u16) -> u32 {\n    return 1;\n};\n\
        @precedence(.add) const (_ <+> _) := fn(left: s32, right: *mut u16) -> u32 {\n    return 2;\n};\n";
    let taken = |statement: &str| located(declared, "small: s16, a: A, wide: u16", statement);
    assert_eq!(taken("let r := small <+> a.size();"), one("N0015", "<+>"), "R-282");
    assert_eq!(taken("let r := small <+> wide;"), one("N0015", "<+>"), "R-282");
}

#[test]
fn a_name_as_an_argument_takes_the_overload_its_parameter_wants() {
    assert_choice_waits_for_its_place();
    let source = "scope main;\n\nconst less := fn(left: u8, right: u8) -> b8 {\n    return left < right;\n};\n\n\
        const less := fn(left: u32, right: u32) -> b8 {\n    return left < right;\n};\n\n\
        const sort := fn(by: fn(left: u32, right: u32) -> b8, first: u32) {};\n\n\
        const sort := fn(by: fn(left: u32, right: u32) -> b8, first: b8) {};\n\n\
        const f := fn(value: u32) {\n    sort(less, value);\n};\n";
    let (_, callees) = body_of(source);
    assert_eq!(callees, ["main.less(u32, u32) -> b8", "main.sort(fn(u32, u32) -> b8, u32) -> void"]);
}

const MONEY: (&str, &str) = (
    "money.nl",
    "scope money;\n\npub const Price := struct {\n    cents: u32;\n};\n\n\
     pub const Price.half := fn(price: Price) -> u8 {\n    return 1;\n};\n\n\
     const Price.hidden := fn(price: Price) -> u8 {\n    return 1;\n};\n",
);
const SHOP: (&str, &str) = (
    "shop.nl",
    "scope shop;\n\nconst .{ Price } := scope \"money\";\n\n\
     pub const Price.twice := fn(price: Price) -> u8 {\n    return 2;\n};\n",
);

/// The codes and lines of a main file's errors beside `MONEY` and `SHOP`.
fn beside_scopes(imports: &str, statements: &str) -> Vec<(String, u64)> {
    let main = format!("scope main;\n\n{imports}\nconst f := fn(price: Price) {{\n{statements}}};\n");
    codes_and_lines(&project_check(&[(MAIN, &main), MONEY, SHOP]).1)
}

#[test]
fn an_attachment_goes_with_its_type_and_a_foreign_one_with_the_import() {
    assert_choice_waits_for_its_place();
    let money = "const .{ Price } := scope \"money\";\n";
    let both = "const .{ Price } := scope \"money\";\nconst shop := scope \"shop\";\n";
    assert_eq!(beside_scopes(money, "    let half := price.half();\n"), []);
    assert_eq!(beside_scopes(both, "    let twice := price.twice();\n"), []);
    let unknown = |line| [("N0008".to_owned(), line)];
    assert_eq!(beside_scopes(money, "    let hidden := price.hidden();\n"), unknown(6), "it is not `pub`, R-222");
    assert_eq!(beside_scopes(money, "    let twice := price.twice();\n"), unknown(6), "`shop` is not imported");
    let again = format!("{money}\nconst Price.half := fn(price: Price) -> u8 {{\n    return 2;\n}};\n");
    let foreign = beside_scopes(&again, "    let half := price.half();\n");
    assert_eq!(foreign, [("N0030".to_owned(), 5)], "the declaring scope's wins, and the use says nothing more");
    let wider = format!("{money}\nconst Price.half := fn(price: Price, by: u32) -> u8 {{\n    return 1;\n}};\n");
    assert_eq!(beside_scopes(&wider, "    let half := price.half();\n"), [("N0030".to_owned(), 5)]);
}

/// Operators over `Price` and `String` in each form R-192 names: symbol prefix and postfix, a leading word over one
/// operand and over two.
const FORMS: &str = "scope main;\n\nconst Price := struct {\n    cents: u32;\n};\n\n\
    const (shout _) := fn(text: String) {};\n\n\
    const (shout _) := fn(price: Price) {};\n\n\
    const (_!) := fn(text: String) {};\n\n\
    const Price.(-_) := fn(price: Price) -> Price {\n    return price;\n};\n\n\
    const Price.(_%%) := fn(price: *Price) -> u32 {\n    return 1;\n};\n\n\
    @precedence(.add) const Price.(_ <+> _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};\n\n\
    const Price.(raise _ by _) := fn(price: Price, by: u32) -> Price {\n    return price;\n};\n\n";

fn formed(statements: &str) -> String {
    format!("{FORMS}const f := fn(price: Price, small: u8) {{\n{statements}}};\n")
}

#[test]
fn a_declared_prefix_and_postfix_symbol_resolve() {
    let (_, callees) = body_of(&formed("    \"hello world\"!;\n    let cost := -price;\n    let share := price%%;\n"));
    let prefix = "main.Price.(-_)(main.Price) -> main.Price";
    assert_eq!(callees, ["main.(_!)(language.core.String) -> void", prefix, "main.Price.(_%%)(*main.Price) -> u32"]);
}

#[test]
fn a_declared_leading_word_resolves_by_its_operands() {
    let source = "    shout \"hello world\";\n    shout price;\n    let raised := raise price by small;\n";
    let (_, callees) = body_of(&formed(source));
    let forms = [
        "main.(shout _)(language.core.String) -> void",
        "main.(shout _)(main.Price) -> void",
        "main.Price.(raise _ by _)(main.Price, u32) -> main.Price",
    ];
    assert_eq!(callees, forms, "`small` widens into the `u32`");
}

#[test]
fn a_declared_infix_symbol_takes_operands_with_their_own_operators() {
    let (body, callees) = body_of(&formed("    let sum := -price <+> price;\n    let less := 3 + -5;\n"));
    let infix = "main.Price.(_ <+> _)(main.Price, main.Price) -> main.Price";
    assert_eq!(callees, ["main.Price.(-_)(main.Price) -> main.Price", infix]);
    assert_eq!(body.integers, [u128::from(u32::MAX - 1)], "negated and folded, R-261, an `s32` of -2");
}

#[test]
fn an_operator_is_called_by_its_name() {
    let source = "    let first := Price.(-_)(price);\n    let second := Price.(raise _ by _)(price, 5);\n    \
        (shout _)(price);\n    let sum := (_ + _)(small, 3);\n";
    let (_, callees) = body_of(&formed(source));
    let named = [
        "main.Price.(-_)(main.Price) -> main.Price",
        "main.Price.(raise _ by _)(main.Price, u32) -> main.Price",
        "main.(shout _)(main.Price) -> void",
    ];
    assert_eq!(callees, named, "and `+` is an intrinsic");
}

#[test]
fn an_operand_no_form_takes_is_one_error_naming_the_form() {
    let error = error_of(&formed("    shout small;\n"));
    assert_eq!((error.code.as_str(), error.message.as_str()), ("N0015", "no operator `(shout _)` takes `u8`"));
    assert_eq!(error.others.len(), 2, "{:?}", error.others);
    let error = error_of(&formed("    let sum := 1 <+> small;\n"));
    assert_eq!((error.code.as_str(), error.message.as_str()), ("N0015", "no operator `<+>` takes `u8` and `u8`"));
    let error = error_of(&formed("    small!;\n"));
    assert_eq!((error.code.as_str(), error.message.as_str()), ("N0015", "no operator `(_!)` takes `u8`"));
}

#[test]
fn in_is_an_infix_operator_any_scope_declares() {
    let source = format!(
        "{FORMS}const (_ in _) := fn(value: u8, price: Price) -> b8 {{\n    return value == 1;\n}};\n\n\
        const f := fn(price: Price, small: u8) {{\n    let found := small in price;\n    \
        let named := (_ in _)(small, price);\n}};\n"
    );
    let (_, callees) = body_of(&source);
    assert_eq!(callees, ["main.(_ in _)(u8, main.Price) -> b8"], "a use and a call by its name");
}

#[test]
fn a_method_takes_its_type_first_and_any_other_attached_function_is_called_through_it() {
    let make = function("u8.g", "a: u32", Returns { result: "u32", value: "a" });
    assert_eq!(located(&make, "v: u8", "let r := u8.g(5);"), []);
    assert_eq!(located(&make, "v: u8", "let r := v.g();"), one("N0008", "g"), "R-185");
    assert_eq!(located(&make, "v: *u8", "let r := v.g();"), one("N0008", "g"));
    let both = function("s32.g", "a: s32", Returns { result: "s32", value: "a" })
        + &function("u8.g", "a: s32", Returns { result: "u8", value: "1" });
    assert_eq!(located(&both, "", "let r := s32.(5).g();"), [], "`u8.g` is no method of an `s32`");
}

// --------------------------------------------------------------------------------------------- reading and writing

#[test]
fn a_reading_and_writing_pair_is_the_reading_one_unless_the_place_demands_writing() {
    let pair = "const A.g := fn(a: *A) {};\nconst A.g := fn(a: *mut A) {};\n";
    assert_eq!(located(pair, "a: A", "let mut m := a; m.g(); a.g();"), [], "R-282");
    assert_eq!(located(pair, "a: *A, m: *mut A", "a.g(); m.g();"), []);
    let (_, callees) = body_of(&beside_struct(pair, "a: A", "let mut m := a; m.g();"));
    assert_eq!(callees, ["main.A.g(*main.A) -> void"], "R-282: nothing demands writing");
    let operators = "@precedence(.add) const A.(_ <+> _) := fn(a: *A, b: u32) -> u32 {\n    return b;\n};\n\
        @precedence(.add) const A.(_ <+> _) := fn(a: *mut A, b: u32) -> u32 {\n    return b;\n};\n";
    assert_eq!(located(operators, "a: A", "let mut m := a; let r := (m <+> 1) + (a <+> 1);"), []);
    let slots = "const A.slot := fn(a: *A, p: *u32) -> *u32 {\n    return p;\n};\n\
        const A.slot := fn(a: *mut A, p: *mut u32) -> *mut u32 {\n    return p;\n};\n\
        const take := fn(value: u32) {};\n";
    let taken = |statement: &str| located(slots, "a: A, p: *mut u32", &format!("let mut m := a; {statement}"));
    assert_eq!(taken("let w: *mut u32 = m.slot(p);"), [], "the place demands writing");
}

/// R-194: `walk` over a `mut` place gives entries to write, though no place asks for them, since what the two return is
/// no reading and writing pair.
#[test]
fn a_pair_of_two_results_is_chosen_by_the_receivers_place() {
    assert_choice_waits_for_its_place();
    let pair = "const Reader := struct { a: *A; };\nconst Writer := struct { a: *mut A; };\n\
        const A.walk := fn(a: *A) -> Reader {\n    return .{ a = a };\n};\n\
        const A.walk := fn(a: *mut A) -> Writer {\n    return .{ a = a };\n};\n";
    let taken = |statement: &str| body_of(&beside_struct(pair, "a: A, pointer: *mut A", statement)).1;
    let reading = "main.A.walk(*main.A) -> main.Reader";
    let writing = "main.A.walk(*mut main.A) -> main.Writer";
    assert_eq!(taken("let w := a.walk();"), [reading]);
    assert_eq!(taken("let mut m := a; let w := m.walk();"), [writing]);
    assert_eq!(taken("let w := pointer.walk();"), [writing]);
}

#[test]
fn a_parameter_both_members_of_a_pair_fit_is_an_error_at_the_argument() {
    let slots = "const A.slot := fn(a: *A) -> *u32 {\n    return A.slot(a);\n};\n\
        const A.slot := fn(a: *mut A) -> *mut u32 {\n    return A.slot(a);\n};\n\
        const take := fn(value: u32) {};\nconst read := fn(value: *u32) {};\n";
    let taken = |statement: &str| located(slots, "a: A", &format!("let mut m := a; {statement}"));
    assert_eq!(taken("take(m.slot());"), one("N0018", "m.slot()"), "both read as the `u32`");
    assert_eq!(taken("read(m.slot());"), [], "only the reading one gives a `*u32` exactly");
    assert_eq!(taken("let v := m.slot();"), []);
    assert_eq!(taken("let v: *u32 = m.slot(); let w: *mut u32 = m.slot();"), []);
}

#[test]
fn a_value_that_cannot_be_written_is_the_error_never_the_candidates() {
    let writes = "const A.f := fn(a: *mut A) {};\nconst A.f := fn(a: *mut A, by: u32) {};\n\
        const touch := fn(a: *mut A, by: u8) {};\nconst touch := fn(a: *mut A, by: u32) {};\n\
        const make := fn(a: A) -> A {\n    return a;\n};\n";
    for (parameters, statement, primary) in [
        ("a: *A", "a.f();", "a"),
        ("a: A", "a.f();", "a"),
        ("a: A", "make(a).f(3);", "make(a)"),
        ("a: *A", "touch(a, 3);", "a"),
    ] {
        let error = error_of(&beside_struct(writes, parameters, statement));
        assert_eq!((error.code.as_str(), error.primary.as_str()), ("N0034", primary), "{statement}: {}", error.message);
        assert_eq!(error.others, [""; 0], "{statement}");
    }
    let error = error_of(&priced("price: *Price", "    price.clear();\n"));
    assert_eq!(error.message, "expected `*mut Price`, found `price`, a `*Price`");
    assert_eq!(error.others, [""; 0]);
}

// ---------------------------------------------------------------------------------------------- operands that join

#[test]
fn operands_that_join_in_neither_direction_are_an_error_whatever_is_declared() {
    let sum = "const (_ + _) := fn(a: s32, b: s32) -> s32 {\n    return a;\n};\n";
    assert_eq!(located(sum, "a: u8, b: s8", "let r := a + b;"), one("N0015", "+"), "R-192");
    let beside = "@precedence(.multiply) const A.(_ <+> _) := fn(a: u8, b: u32) -> u8 {\n    return a;\n};\n";
    assert_eq!(located(beside, "a: u8, b: u16", "let r := a + b;"), [], "a join");
}

#[test]
fn a_free_operator_of_a_third_type_is_reached_by_widening_unless_the_operands_never_join() {
    let free = "@precedence(.add) const (_ <+> _) := fn(a: u32, b: u32) -> u32 {\n    return a;\n};\n";
    for parameters in ["a: u8, b: u8", "a: u8, b: u16", "a: *u8, b: u16"] {
        let source = format!("scope main;\n\n{free}const f := fn({parameters}) {{\n    let r := a <+> b;\n}};\n");
        assert_eq!(body_of(&source).1, ["main.(_ <+> _)(u32, u32) -> u32"], "R-186, R-282: {parameters}");
    }
    let signed = "@precedence(.add) const (_ <+> _) := fn(a: s32, b: s32) -> s32 {\n    return a;\n};\n";
    assert_eq!(located(signed, "a: u8, b: s8", "let r := a <+> b;"), one("N0015", "<+>"), "R-192: no join");
}

/// A free operator over the types of an attached one is legal, and a use that sees both names both, R-192.
#[test]
fn a_free_operator_beside_the_attached_one_is_an_error_at_a_use() {
    let free = "const (_ + _) := fn(a: u32, b: u32) -> u32 {\n    return a;\n};\n";
    let error = error_of(&beside_struct(free, "a: u32, b: u32", "let r := a + b;"));
    assert_eq!(
        (error.code.as_str(), error.primary.as_str(), error.others.len()),
        ("N0018", "+", 2),
        "{:?}",
        error.others
    );
    assert_eq!(located(free, "a: u16, b: u16", "let r := a + b;"), [], "`u16`'s own fits exactly");
}

/// An operand of the table below: how it is written, and whether a parameter of each pointer to its type takes it.
struct TableOperand {
    written: &'static str,
    reads: bool,
    writes: bool,
}

/// A distinct number `M`, a `*M`, a `*mut M`, a `mut` place of an `M`, and a number without a type.
const TABLE_OPERANDS: &[TableOperand] = &[
    TableOperand { written: "value", reads: true, writes: false },
    TableOperand { written: "reading", reads: true, writes: false },
    TableOperand { written: "writing", reads: true, writes: true },
    TableOperand { written: "place", reads: true, writes: true },
    TableOperand { written: "1", reads: true, writes: false },
];

/// A program's own operator over `M`, `*M` or `*mut M` beside the one that `M` inherits, for every pair of operands:
/// one attached to `M` replaces the inherited one wherever it takes the operands, R-033, a free one leaves two that a
/// use cannot choose between, beside the inherited one and beside an attached one in either order, R-192, and where the
/// own ones do not take them the inherited one does.
#[test]
fn an_own_operator_over_a_distinct_number_or_its_pointers_stands_before_the_inherited_one() {
    const OWNERS: &[&[&str]] = &[&["M."], &[""], &["", "M."], &["M.", ""]];
    let mut wrong = String::new();
    for (owners, parameter) in OWNERS.iter().flat_map(|owners| ["M", "*M", "*mut M"].map(|own| (owners, own))) {
        let mut source = "scope main;\n\nconst M := distinct s32;\n\n".to_owned();
        for owner in *owners {
            source += &format!(
                "const {owner}(_ + _) := fn(left: {parameter}, right: {parameter}) -> u32 {{\n    return 9;\n}};\n\
                 const {owner}(_ == _) := fn(left: {parameter}, right: {parameter}) -> u32 {{\n    return 9;\n}};\n\
                 const {owner}(-_) := fn(operand: {parameter}) -> u32 {{\n    return 9;\n}};\n"
            );
        }
        let mut uses: Vec<(String, bool)> = Vec::new();
        for left in TABLE_OPERANDS {
            let is_taken = |operand: &TableOperand| match parameter {
                "*mut M" => operand.writes,
                _ => operand.reads,
            };
            if left.written != "1" {
                uses.push((format!("-{}", left.written), is_taken(left)));
            }
            for right in TABLE_OPERANDS.iter().filter(|right| [left.written, right.written] != ["1", "1"]) {
                for symbol in ["+", "=="] {
                    let written = format!("{} {symbol} {}", left.written, right.written);
                    uses.push((written, is_taken(left) && is_taken(right)));
                }
            }
        }
        for (index, (written, _)) in uses.iter().enumerate() {
            source += &format!(
                "const f{index} := fn(value: M, reading: *M, writing: *mut M) {{\n    let mut place := value;\n    \
                 let given := {written};\n}};\n"
            );
        }
        let database = database_of(&source);
        for (index, (written, is_taken)) in uses.iter().enumerate() {
            let (body, callees) = body_named(&database, &format!("f{index}"));
            let codes: Vec<String> = body.diagnostics.iter().map(|error| error.code.to_string()).collect();
            let is_free_among = owners.contains(&"");
            let own = usize::from(*is_taken && !is_free_among);
            let expected_codes: &[&str] = if *is_taken && is_free_among { &["N0018"] } else { &[] };
            if codes != expected_codes || callees.len() != own {
                wrong += &format!("{owners:?}({parameter}) {written}: {codes:?} {callees:?}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
    let free = "const M := distinct s32;\nconst (_ + _) := fn(a: *M, b: *M) -> M {\n    return M.(9);\n};\n";
    let error = error_of(&beside_struct(free, "a: *mut M, b: M", "let r := a + b;"));
    assert_eq!((error.code.as_str(), error.others.len()), ("N0018", 2), "both are named: {:?}", error.others);
    let wrapped = "const M := distinct s32;\nconst M.(_ - _) := fn(a: M, b: ?M) -> M {\n    return a;\n};\n";
    let (_, callees) = body_of(&beside_struct(wrapped, "m: M", "let r := m - m;"));
    assert_eq!(callees.len(), 1, "an attached one that takes an operand by a conversion replaces the inherited one");
}

/// A free operator over `M` beside an attached one over `*M` and the other way round: the one that takes every operand
/// without a conversion is called, R-186, which a `*mut M` decides for `M`, and where both do so the use sees both.
#[test]
fn a_free_and_an_attached_operator_over_a_distinct_number_and_its_pointer_go_by_their_tiers() {
    let mut wrong = String::new();
    for (own, free) in [("*M", "M"), ("M", "*M")] {
        let declared = |owner: &str, parameter: &str| {
            format!("const {owner}(_ - _) := fn(a: {parameter}, b: {parameter}) -> u32 {{\n    return 9;\n}};\n")
        };
        let owners = format!("const M := distinct s32;\n{}{}", declared("M.", own), declared("", free));
        for left in ["value", "reading", "writing"] {
            for right in ["value", "reading", "writing"] {
                let given = "value: M, reading: *M, writing: *mut M";
                let source = beside_struct(&owners, given, &format!("let r := {left} - {right};"));
                let (body, callees) = body_named(&database_of(&source), "f");
                let codes: Vec<String> = body.diagnostics.iter().map(|error| error.code.to_string()).collect();
                let is_told = [left, right].contains(&"writing");
                let is_right = match callees.as_slice() {
                    [callee] => is_told && callee.contains("(main.M, main.M)") && codes.is_empty(),
                    _ => !is_told && codes == ["N0018"],
                };
                if !is_right {
                    wrong += &format!("attached {own}, free {free}, {left} - {right}: {codes:?} {callees:?}\n");
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_shift_keeps_its_left_type_and_widens_its_amount() {
    let shift = "@precedence(.shift) const A.(_ << _) := fn(a: A, by: u32) -> A {\n    return a;\n};\n";
    assert_eq!(located(shift, "a: A, b: u16", "let r: A = a << b; let s := a << 3;"), [], "R-116");
    assert_eq!(located(shift, "a: A, b: s8", "let r := a << b;"), one("N0015", "<<"));
    assert_eq!(located("", "a: u8, b: u16", "let r: u8 = a << b;"), [], "a `u16` count joins no `u8`");
}

// ------------------------------------------------------------------------------------ choices over a whole expression

#[test]
fn untyped_arguments_default_together_over_the_whole_expression() {
    let two = function("g", "a: s32", Returns { result: "s32", value: "a" })
        + &function("g", "a: s64", Returns { result: "s64", value: "a" });
    assert_eq!(located(&two, "", "let r: s32 = g(2) + g(3);"), [], "R-261");
    assert_eq!(located(&two, "", "let r: s32 = g(g(2)) + g(3);"), []);
    assert_eq!(located(&two, "w: s64", "let r: s64 = g(2) + w;"), []);
    let symbols = |statement: &str| body_of(&beside_struct(&two, "w: s64", statement)).1;
    assert_eq!(symbols("let r := g(2) + g(3);"), ["main.g(s32) -> s32"]);
    assert_eq!(symbols("let r := w + g(3);"), ["main.g(s64) -> s64"], "the operand beside it chooses");
}

/// The receiver of a method waits as an argument does, and each type that it may have brings its functions.
#[test]
fn a_receiver_that_waits_is_chosen_by_what_its_method_takes() {
    let declared = function("pick", "a: u32", Returns { result: "A", value: ".{ x = a }" })
        + &function("pick", "a: u64", Returns { result: "u64", value: "a" })
        + &function("A.g", "a: A, b: b8", Returns { result: "u8", value: "1" })
        + &function("u64.g", "a: u64, b: u64", Returns { result: "u8", value: "2" });
    let symbols = |statement: &str| body_of(&beside_struct(&declared, "b: b8, w: u64", statement)).1;
    assert_eq!(symbols("let r := pick(1).g(b);"), ["main.pick(u32) -> main.A", "main.A.g(main.A, b8) -> u8"]);
    assert_eq!(symbols("let r := pick(1).g(w);"), ["main.pick(u64) -> u64", "main.u64.g(u64, u64) -> u8"]);
}

#[test]
fn several_derivations_are_one_error_at_the_root_call_with_each_use_they_differ_at() {
    let two = |name: &str| {
        function(name, "a: u8", Returns { result: "u8", value: "a" })
            + &function(name, "a: u64", Returns { result: "u64", value: "a" })
    };
    let both = two("p") + &two("g");
    let named = |declared: &str, statement: &str| {
        let error = error_of(&beside_struct(declared, "", statement));
        assert_eq!(error.code, "N0018", "{statement}: {}", error.message);
        (error.primary, error.others.join(" "))
    };
    let told = |primary: &str, others: &str| (primary.to_owned(), others.to_owned());
    assert_eq!(named(&both, "let r := p(g(1));"), told("p", "g g g p p"), "R-282: neither is an `s32`");
    let pick = function("pick", "a: u8", Returns { result: "u8", value: "a" })
        + &function("pick", "a: u64", Returns { result: "u8", value: "1" });
    let inside = both + &pick + "const h := fn(a: u8) {};\n";
    assert_eq!(named(&inside, "h(pick(1));"), told("h", "pick pick pick"), "the outermost call");
    assert_eq!(named(&inside, "let r := pick(1);"), told("pick", "pick pick"));
}

#[test]
fn a_type_wanted_that_no_overload_gives_is_an_error_naming_what_they_give() {
    let two = function("g", "a: u8", Returns { result: "u8", value: "a" })
        + &function("g", "a: u64", Returns { result: "u64", value: "a" });
    let error = error_of(&beside_struct(&two, "", "let r: b8 = g(1);"));
    assert_eq!((error.code.as_str(), error.primary.as_str()), ("N0009", "g"));
    assert_eq!(error.message, "expected `b8`, found one of `u8`, `u64`");
}

// ----------------------------------------------------------------------------------------- one mistake, one error

#[test]
fn independent_mistakes_are_one_error_each_and_a_consequence_none() {
    let times = "const A.(_ * _) := fn(a: A, b: A) -> A {\n    return a;\n};\n";
    let both = located(times, "p: A, c: b8", "let r := (p * c) + (c * p);");
    assert_eq!(both, [one("N0015", "*"), one("N0015", "*")].concat(), "R-142, and `+` over them says nothing");
}

#[test]
fn an_unread_overload_is_the_one_error_of_its_calls() {
    assert_choice_waits_for_its_place();
    let free = "const g := fn(a: gone) -> u8 {\n    return 1;\n};\nconst g := fn(a: b8) -> u8 {\n    return 1;\n};\n";
    assert_eq!(located(free, "", "let r := g(5);"), one("N0008", "gone"), "R-309");
    assert_eq!(located(free, "c: b8", "let r := g(c);"), one("N0008", "gone"));
    let attached = "const A.g := fn(a: A, b: gone) -> u8 {\n    return 1;\n};\n\
        const A.g := fn(a: A, b: b8) -> u8 {\n    return 1;\n};\n";
    assert_eq!(located(attached, "a: A", "let r := A.g(a, 5);"), one("N0008", "gone"));
}

#[test]
fn an_attached_function_of_a_fields_name_is_an_error_at_its_name() {
    let method = function("A.x", "a: A", Returns { result: "u32", value: "1" });
    assert_eq!(located(&method, "", ""), one("N0030", "A.x"), "R-185");
    assert_eq!(located(&function("A.y", "a: A", Returns { result: "u32", value: "1" }), "a: A", "let r := a.y();"), []);
}

#[test]
fn a_second_function_no_use_tells_apart_is_one_error_at_the_later() {
    assert_choice_waits_for_its_place();
    let twice = function("g", "a: u8", Returns { result: "u8", value: "a" })
        + &function("g", "a: u8", Returns { result: "u8", value: "a" });
    assert_eq!(located(&twice, "a: u8", "let r := g(a) + g(a);"), one("N0030", "g"), "the uses take the first, R-186");
    let owners = function("u8.g", "a: u8", Returns { result: "u8", value: "a" })
        + &function("u16.g", "a: u8", Returns { result: "u8", value: "a" });
    assert_eq!(located(&owners, "", ""), [], "two owners' are two");
}

#[test]
fn a_refused_attachment_is_the_one_error_of_the_uses_that_meant_it() {
    let foreign = "const u32.(_ + _) := fn(a: u32, b: A) -> u32 {\n    return a;\n};\n";
    let errors = located(foreign, "p: A, c: u32", "let r := c + p;");
    assert_eq!(errors.iter().map(|error| error.0.as_str()).collect::<Vec<_>>(), ["N0030"], "{errors:?}");
    let misspelt = located("const Aa.g := fn(a: A) {};\n", "a: A", "let x := a.x;");
    assert_eq!(misspelt, one("N0008", "Aa"), "R-309");
}

#[test]
fn a_new_infix_symbol_names_its_group_and_keeps_it() {
    assert_choice_waits_for_its_place();
    let ungrouped = "const (_ <+> _) := fn(a: u8, b: u8) -> u8 {\n    return a;\n};\n";
    let errors = located(ungrouped, "a: u8", "let r := a <+> a;");
    assert_eq!(errors.iter().map(|error| error.0.as_str()).collect::<Vec<_>>(), ["N0024"], "{errors:?}");
    let second = "@precedence(.multiply) const (_ + _) := fn(a: b8, b: b8) -> b8 {\n    return a;\n};\n";
    let errors = located(second, "", "");
    assert_eq!(errors.iter().map(|error| error.0.as_str()).collect::<Vec<_>>(), ["N0024"], "{errors:?}");
}

#[test]
fn a_prefix_the_scalar_lacks_is_an_error_of_the_program() {
    for parameter in ["u32", "b8"] {
        assert_eq!(located("", &format!("a: {parameter}"), "let r := -a;"), one("N0015", "-"), "R-116: {parameter}");
    }
    assert_eq!(located("", "a: s32", "let r := ~a;"), one("N0015", "~"), "R-116: only unsigned integers");
}

/// The shift that a program attaches to `s32`, which `language/core` has none for.
const SIGNED_SHIFT: &str =
    "@precedence(.shift) const s32.(_ << _) := fn(value: s32, count: s32) -> s32 {\n    return value;\n};\n";

#[test]
fn a_shift_that_a_program_attaches_to_a_signed_integer_is_found() {
    let callees = |statements: &str| body_of(&beside_struct(SIGNED_SHIFT, "a: s32, b: u32", statements)).1;
    let shifted = ["main.s32.(_ << _)(s32, s32) -> s32"];
    assert_eq!(callees("let r := a << a;"), shifted);
    assert_eq!(callees("let r := a << 3;"), shifted, "R-116: the count is of the type it shifts");
    assert_eq!(callees("let r: s32 = 1 << a;"), shifted, "R-116: the place picks among the shifts");
    assert_eq!(callees("let r: s32 = (1 << a);"), shifted, "in parentheses too");
    assert!(callees("let r: u32 = 1 << b;").is_empty(), "the shift of `language/core` is an intrinsic");
}

#[test]
fn a_shift_of_an_untyped_number_that_is_a_whole_statement_names_those_that_fit() {
    let error = error_of(&beside_struct(SIGNED_SHIFT, "a: s32", "let r := 1 << a;"));
    assert_eq!((error.code.as_str(), error.primary.as_str()), ("N0042", "<<"), "{}", error.message);
    assert_eq!(error.others, ["s32.(_ << _)"], "R-116: one or several");
}

#[test]
fn r122_the_number_that_a_shift_names_is_shown_without_padding() {
    let body = r"let r := MASK\  _X + 1 << a;";
    let source = beside_struct("const MASK_X := 1;", "a: u8", body);
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let [error] = &diagnostics[..] else { panic!("one error: {diagnostics:?}") };
    assert_eq!(error["edits"][0]["text"], "u64.(MASK_X + 1)", "{error}");
    assert!(error["notes"].to_string().contains("`u64.(MASK_X + 1) << ...`"), "{error}");
}

#[test]
fn a_count_that_the_shifted_type_does_not_hold_is_an_error_at_the_literal() {
    assert_choice_waits_for_its_place();
    let shift = SIGNED_SHIFT.replace("s32", "s8");
    assert_eq!(located(&shift, "a: s8", "let r := a << 300;"), one("N0010", "300"));
}

// ------------------------------------------------------------------------------------------------- many and edited

#[test]
fn an_edited_program_resolves_as_a_fresh_one() {
    let edits = [
        "",
        "const g := fn(value: u8) -> u8 {\n    return value;\n};\n",
        "const g := fn(value: u64) -> u64 {\n    return value;\n};\nconst u32.h := fn(value: *u32) {};\n",
        "const u32.h := fn(value: *u32) {};\nconst u32.h := fn(value: *mut u32) {};\n",
        "const u23.h := fn(value: u32) {};\nconst (_ + _) := fn(a: b8, b: b8) -> b8 {\n    return a;\n};\n",
        "const g := fn(value: u32, by: u32) -> u32 {\n    return by;\n};\n@precedence(.multiply) const (_ + _) := \
         fn(a: b8, b: b8) -> b8 {\n    return a;\n};\n",
    ];
    let source = |edit: &str| {
        format!(
            "scope main;\n\n{edit}\nconst g := fn(value: u32) -> u32 {{\n    return value;\n}};\n\n\
             const f := fn(a: u8, c: b8) {{\n    let mut b: u32 = g(a);\n    b.h();\n    let r := c + c;\n}};\n"
        )
    };
    let path = Path::new(SOURCE_PATH);
    let answer = |database: &Database| {
        let file = database.file(path).expect("the file is held");
        let (body, callees) = body_named(database, "f");
        (database.file_check_diagnostics(file), callees, body.expressions.clone())
    };
    let mut edited = database_of(&source(edits[0]));
    answer(&edited);
    for edit in edits.iter().cycle().skip(1).take(2 * edits.len()) {
        let text = source(edit);
        edited.apply_edit(&[path.to_owned()], vec![SourceText::read(text.clone().into_bytes())]);
        assert_eq!(answer(&edited), answer(&database_of(&text)), "after the edit to {edit:?}");
    }
}

/// R-186: `.{ ... }` and `.name` exclude each candidate whose parameter they cannot build.
#[test]
fn a_literal_without_a_type_excludes_what_its_names_do_not_build() {
    let declared = "const B := struct { y: u32; };\nconst C := struct { x: u32; z: u32; };\n\
        const D := struct { x: u32; z: u32 = 1; };\nconst P := union { p; q: u32; };\nconst Q := union { p: u32; r; };\n\
        const s := fn(a: A) {};\nconst s := fn(b: B) {};\nconst s := fn(c: C) {};\n\
        const both := fn(a: A) {};\nconst both := fn(d: D) {};\n\
        const u := fn(p: P) {};\nconst u := fn(q: Q) {};\n";
    let errors = |statement: &str| located(declared, "", statement);
    assert_eq!(errors("s(.{ x = 1 }); s(.{ y = 1 }); s(.{ x = 1, z = 2 });"), []);
    assert_eq!(errors("u(.p); u(.p(1)); u(.q(1)); u(.r);"), []);
    assert_eq!(errors("both(.{ x = 1 });"), one("N0018", "both"));
    assert_eq!(errors("s(.{ w = 1 });"), one("N0012", "s"));
}

const VECTORS: &str = "@precedence(.multiply) const (_ * _) := fn(a: A, v: f32x4) -> A {\n    return a;\n};\n\
    const mix := fn(a: u32, v: f32x4) -> f32x4 {\n    return v;\n};\n\
    const mix := fn(a: u64, v: f32x4) -> u64 {\n    return a;\n};\n";

/// A program's operator beside a vector, and a use beside one that its type chooses.
#[test]
fn an_operand_with_lanes_chooses_as_any_other() {
    let errors = |statement: &str| located(VECTORS, "a: A, v: f32x4", statement);
    assert_eq!(errors("let r := a * v;"), [], "R-192");
    assert_eq!(errors("let r := v * mix(1, v); let s := mix(1, v) + v;"), [], "R-282");
    assert_eq!(errors("let r := v * v;"), [], "the language's own, R-045");
}

/// An operator that its scope keeps to itself is none of another scope's, whatever else is attached, R-222.
#[test]
fn a_private_operator_is_found_in_its_own_scope_alone() {
    let source = |visible: &str| {
        format!(
            "scope a;\n\npub const P := struct {{\n    x: u32;\n}};\n\n\
             @precedence(.add) {visible}const P.(_ + _) := fn(p: P, q: P) -> P {{\n    return p;\n}};\n\n\
             {visible}const P.(-_) := fn(p: P) -> P {{\n    return p;\n}};\n"
        )
    };
    let main = "scope main;\n\nconst .{ P } := scope \"a\";\n\nconst f := fn(p: P) {\n    let r := p + p;\n    let s := -p;\n};\n";
    let errors = |visible: &str| codes_and_lines(&project_check(&[(MAIN, main), ("a.nl", &source(visible))]).1);
    assert_eq!(errors("pub "), []);
    assert_eq!(errors(""), [("N0015".to_owned(), 6), ("N0015".to_owned(), 7)]);
}

const TURNS: &str = "const Dir := enum { north; south; };\nconst Turn := enum { left; right; };\n\
    const (_ == _) := fn(d: A, e: A) -> b8 {\n    return true;\n};\n\
    const get := fn(a: u32) -> Dir {\n    return .north;\n};\nconst get := fn(a: u32) -> u32 {\n    return a;\n};\n\
    const way := fn(a: u32) -> Dir {\n    return .north;\n};\nconst way := fn(a: u32) -> Turn {\n    return .left;\n};\n";

/// A declared `==` takes nothing from the language's own over an enum, which also chooses what waits beside it.
#[test]
fn an_enum_compares_beside_a_declared_operator_and_chooses_what_waits() {
    let errors = |statement: &str| located(TURNS, "x: u32, d: Dir, a: A", statement);
    assert_eq!(errors("let r := d == d; let s := d == .north; let t := a == a;"), [], "R-110");
    assert_eq!(errors("let r := get(x) == d; let s := d != way(x); let t := way(x) == .left;"), [], "R-282");
    assert_eq!(errors("let r := d == a;"), one("N0015", "=="));
}

/// The declared operator over a vector and a scalar that the language takes no vector beside.
#[test]
fn an_operator_over_a_vector_and_another_scalar_is_found() {
    let plus = "@precedence(.add) const (_ + _) := fn(a: f32x4, n: u32) -> f32x4 {\n    return a;\n};\n";
    assert_eq!(located(plus, "v: f32x4, n: u32, w: f32", "let r := v + n; let s := v + v; let t := v + w;"), []);
}

/// R-186: a list builds a vector, a slice and an array.
#[test]
fn a_list_without_a_type_builds_what_holds_elements() {
    for listed in ["u32x2", "Slice(*u32)", "u32[2]"] {
        let declared = format!("const s := fn(o: {listed}) {{}};\nconst s := fn(o: u32) {{}};\n");
        assert_eq!(located(&declared, "", "s(.{ 1, 2 });"), [], "{listed}");
    }
}

#[test]
fn a_form_that_no_use_reaches_is_one_error_at_its_declaration() {
    let form = "const (wait until _) := fn(p: u32) -> u32 {\n    return p;\n};\n";
    assert_eq!(located(form, "n: u32", "let s := wait until n;"), one("N0015", "(wait until _)"), "R-142");
}

/// R-031, R-185: a widened operand stands in a temporary, so an operator that writes through it does not take it.
#[test]
fn an_operand_that_widens_is_never_written_through() {
    let writes = "@precedence(.add) const (_ <+> _) := fn(a: s16, b: *mut s16) -> s16 {\n    return a;\n};\n";
    let reads = "@precedence(.add) const (_ <+> _) := fn(a: s16, b: s16) -> u64 {\n    return 1;\n};\n";
    let local = "let mut count := n; let r := a <+> count;";
    assert_eq!(located(&format!("{writes}{reads}"), "a: s16, n: u8", local), [], "the reading one alone takes it");
    assert_eq!(located(writes, "a: s16, n: u8", local), one("N0015", "<+>"));
}

/// R-282: a call that resolves over one with an error hands the silence on.
#[test]
fn a_use_over_a_call_of_a_mistaken_call_says_nothing_more() {
    let declared = "const weigh := fn(v: *mut u64) -> u32 {\n    return 1;\n};\n\
        const again := fn(v: u32) -> u32 {\n    return v;\n};\n\
        @precedence(.add) const (_ <+> _) := fn(a: b8, b: b8) -> b8 {\n    return a;\n};\n";
    let found = located(declared, "v: *u64", "let r := again(weigh(v)) <+> 3;");
    assert_eq!(found, one("N0009", "v"));
}

/// R-031, R-185: the pointer that a choice gives is read and widened, and its operator takes the address of that.
#[test]
fn a_chosen_pointer_operand_widens_beside_the_other() {
    let declared = "const least := fn(a: u32) -> *u8 {\n    return &least_kept;\n};\n\
        const least_kept: u8 = 1;\n\
        const held := fn(a: u64) -> u32 {\n    return 1;\n};\nconst held := fn(a: s64) -> b8 {\n    return true;\n};\n\
        @precedence(.add) const u64.(_ <+> _) := fn(a: *u64, b: u64) -> u64 {\n    return b;\n};\n";
    assert_eq!(located(declared, "n: u64", "let r := least(held(3)) <+> n;"), []);
}

/// R-282: beside an operand that joining widened, the other one still converts, a `*mut s32` to a `*s32`.
#[test]
fn an_operand_converts_beside_one_that_widened() {
    let pointers = "@precedence(.add) const (_ <+> _) := fn(a: *s32, b: *s32) -> u64 {\n    return 1;\n};\n";
    let value = "@precedence(.add) const (_ <+> _) := fn(a: *s32, b: s32) -> u64 {\n    return 1;\n};\n";
    assert_eq!(located(pointers, "p: *mut s32, n: u8", "let r := p <+> n;"), []);
    let wide = "@precedence(.add) const (_ <+> _) := fn(a: *u8, b: s64) -> u64 {\n    return 1;\n};\n";
    let twice = "@precedence(.add) const (_ <+> _) := fn(a: *s32, b: s64) -> u64 {\n    return 1;\n};\n";
    assert_eq!(located(&format!("{wide}{twice}"), "p: *u8, n: s32", "let r := p <+> n;"), [], "joined, none widens on");
    let both = located(&format!("{pointers}{value}"), "p: *mut s32, n: u8", "let r := p <+> n;");
    assert_eq!(both.first().map(|one| one.0.as_str()), Some("N0018"));
}

/// R-192, R-282: an operand before a postfix operator widens as any operand does.
#[test]
fn an_operand_before_a_postfix_operator_widens() {
    assert_eq!(located("const (_!) := fn(a: u32) -> u32 {\n    return a;\n};\n", "n: u8", "let r := n!;"), []);
}

/// R-192: a literal brings the operators of every integer type, a shift's too.
#[test]
fn a_shift_of_a_boolean_by_a_literal_finds_the_one_of_an_integer() {
    let shift = "@precedence(.shift) const s64.(_ << _) := fn(a: b8, b: s64) -> s64 {\n    return b;\n};\n";
    assert_eq!(located(shift, "flag: b8", "let r := flag << 61;"), []);
}
