//! What a scope attaches and declares free: the errors of a name declared twice, R-186, of a foreign attachment the
//! type's own scope already has, R-222, of a function a field hides, R-185, and of an operator's name, R-192.

use harness::sim::Seed;

use super::super::check::{
    MAIN, assert_checks, assert_one_error_at, assert_one_error_naming, codes_and_lines, platform_with_std,
    project_check,
};

const MONEY: (&str, &str) = (
    "money.nl",
    "scope money;\n\npub const Price := struct {\n    cents: u32;\n};\n\n\
     pub const Price.half := fn(price: Price) -> Price {\n    return price;\n};\n\n\
     const Price.hidden := fn(price: Price) -> Price {\n    return price;\n};\n",
);

/// The codes and lines of the errors of a main file that declares `declarations` from its line 5 on.
fn declared(declarations: &str) -> Vec<(String, u64)> {
    let main = format!("scope main;\n\nconst .{{ Price }} := scope \"money\";\n\n{declarations}");
    codes_and_lines(&project_check(&[(MAIN, &main), MONEY]).1)
}

fn duplicate(line: u64) -> [(String, u64); 1] {
    [("N0030".to_owned(), line)]
}

#[test]
fn a_second_declaration_no_use_tells_apart_is_an_error_at_it() {
    let body = "fn(value: u8) -> u8 {\n    return value;\n};\n";
    let other = "fn(value: b8) -> u8 {\n    return 1;\n};\n";
    for name in ["f", "u8.f", "(_<+>)", "(shout _)", "(+-_)"] {
        assert_eq!(declared(&format!("const {name} := {body}const {name} := {other}")), [], "{name} overloads");
        assert_eq!(declared(&format!("const {name} := {body}const {name} := {body}")), duplicate(8), "{name}");
    }
    let prefix_beside_postfix = format!("const (+-_) := {body}const (_+-) := {body}");
    assert_eq!(declared(&prefix_beside_postfix), [], "a prefix and a postfix are two names");
}

#[test]
fn a_foreign_attachment_of_a_name_the_types_scope_has_is_an_error_at_it() {
    let attached = |name: &str| format!("const Price.{name} := fn(price: Price) -> u8 {{\n    return 1;\n}};\n");
    assert_eq!(declared(&attached("half")), duplicate(5));
    assert_eq!(declared(&attached("hidden")), [], "a private one is not seen, R-222");
    assert_eq!(declared(&attached("(-_)")), []);
    assert_eq!(declared(&attached("cents")), duplicate(5), "a field's name, R-185");
}

#[test]
fn an_operators_name_states_its_operands_and_is_not_the_languages() {
    let unary = "fn(value: u8) -> u8 {\n    return value;\n};\n";
    assert_eq!(
        declared(&format!("@precedence(.add) const (_ <+> _) := {unary}")),
        [("N0012".to_owned(), 5)],
        "two marked, one taken"
    );
    assert_eq!(declared(&format!("const (raise _ by _) := {unary}")), [("N0012".to_owned(), 5)]);
    for name in ["(&_)", "(*_)", "(not _)"] {
        assert_eq!(declared(&format!("const {name} := {unary}")), [("N0015".to_owned(), 5)], "{name}");
    }
}

#[test]
fn a_form_no_use_reaches_is_refused_where_it_is_declared() {
    let refused =
        [("(plus _ _)", 2, "(plus _ to _)"), ("(raise up _)", 1, "(raise _)"), ("(shout _ or _)", 2, "(shout _ to _)")];
    for (name, count, form) in refused {
        let parameters = ["left: u8", "right: u8"][..count].join(", ");
        let main = format!("scope main;\n\nconst {name} := fn({parameters}) -> u8 {{\n    return left;\n}};\n");
        let diagnostics = project_check(&[(MAIN, &main)]).1;
        assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 3)], "{name}");
        let text = diagnostics[0].to_string();
        assert!(text.contains("leading word"), "{name} names the forms that work: {text}");
        assert!(text.contains(form), "{name} names the forms that work: {text}");
    }
    for name in ["(plus _ to _)", "(combine _ with _)"] {
        assert_eq!(declared(&format!("const {name} := fn(left: u8, right: u8) -> u8 {{\n    return left;\n}};\n")), []);
    }
    assert_eq!(declared("const (raise _ up) := fn(left: u8) -> u8 {\n    return left;\n};\n"), []);
}

#[test]
fn r185_attached_function_is_called_through_its_receiver() {
    const ATTACHED_CALLS: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.doubled := fn(reading: *Reading) -> s64 {
    return reading.value + reading.value;
};

const Reading.sum := fn(reading: Reading) -> s64 {
    return reading.value;
};

const scaled := fn(reading: *Reading, factor: s64) -> s64 {
    return reading.value * factor;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    let reading: Reading = .{ sensor = 1, value = 2 };
    let pointers := reading.doubled() + Reading.doubled(&reading) + scaled(&reading, 3);
    let values := reading.sum() + Reading.sum(reading) + sample().sum();
    return pointers + values;
};
";
    const FREE_STAYS_FREE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const scaled := fn(reading: *Reading, factor: s64) -> s64 {
    return reading.value * factor;
};

const total := fn() -> s64 {
    let reading: Reading = .{ sensor = 1, value = 2 };
    return reading.scaled(3);
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(
        &platform,
        ATTACHED_CALLS,
        "`*Reading` and by-value `Reading` receivers, called on a value, on the type and on a call",
    );
    assert_one_error_at(
        &platform,
        FREE_STAYS_FREE,
        14,
        "a free function called as an attachment of its first parameter",
    );
}

#[test]
fn r185_batch_attaches_to_slice_and_a_slice_call_finds_only_slice() {
    const BATCH_ATTACHMENT: &[u8] = br"scope main;

const Entity := struct {
    health: u32;
};

const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32) {
    for entity in entities {
        entity.health = entity.health - amount;
    }
};

const strike := fn(entities: Slice(*mut Entity)) {
    entities.damage(1);
    Slice.damage(entities, 2);
};
";
    const SLICE_CALL_ON_ELEMENT_ATTACHMENT: &[u8] = br"scope main;

const Entity := struct {
    health: u32;
};

const Entity.doubled := fn(entity: *Entity) -> u32 {
    return entity.health + entity.health;
};

const total := fn(entities: Slice(*Entity)) -> u32 {
    return entities.doubled();
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, BATCH_ATTACHMENT, "`entities.damage(1)` and `Slice.damage(entities, 2)` call the batch");
    assert_one_error_at(
        &platform,
        SLICE_CALL_ON_ELEMENT_ATTACHMENT,
        12,
        "`entities.doubled()` on a `Slice(*Entity)` where only `Entity` attaches `doubled`",
    );
}

#[test]
fn r185_mut_receiver_takes_mut_only_from_a_mut_place() {
    const MUT_RECEIVER: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const twice := fn(counter: *mut Counter) {
    counter.bump();
    counter.bump();
};

const bumped := fn() -> u32 {
    let mut counter: Counter = .{ count = 0 };
    counter.bump();
    Counter.bump(&mut counter);
    twice(&mut counter);
    return counter.count;
};
";
    const MUT_RECEIVER_ON_LET: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const bumped := fn() -> u32 {
    let counter: Counter = .{ count = 0 };
    counter.bump();
    return counter.count;
};
";
    const MUT_RECEIVER_ON_READ_POINTER: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const peek := fn(counter: *Counter) -> u32 {
    counter.bump();
    return counter.count;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, MUT_RECEIVER, "a `*mut` receiver from a `let mut` local and from a `*mut` parameter");
    assert_one_error_naming(
        &platform,
        MUT_RECEIVER_ON_LET,
        (13, 5),
        "`counter` must be `let mut`",
        "a `*mut` receiver from a `let` local names the local",
    );
    assert_one_error_naming(
        &platform,
        MUT_RECEIVER_ON_READ_POINTER,
        (12, 5),
        "`counter`",
        "a `*mut` receiver from a `*Counter` names the pointer",
    );
}

#[test]
fn r185_constructor_attachment_serves_every_type_it_builds() {
    const CONSTRUCTOR_ATTACHMENT: &[u8] = br"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Pair.swap := fn(pair: *mut Pair($T)) {
    let first := pair.first;
    pair.first = pair.second;
    pair.second = first;
};

const swapped := fn() -> u64 {
    let mut numbers: Pair(u32) = .{ first = 1, second = 2 };
    numbers.swap();
    let mut sizes: Pair(u64) = .{ first = 3, second = 4 };
    sizes.swap();
    return sizes.first;
};
";
    const CONSTRUCTOR_ATTACHMENT_ELSEWHERE: &[u8] = br"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Boxed := struct(T: type) {
    value: T;
};

const Pair.swap := fn(pair: *mut Pair($T)) {
    let first := pair.first;
    pair.first = pair.second;
    pair.second = first;
};

const swapped := fn() -> u32 {
    let mut boxed: Boxed(u32) = .{ value = 1 };
    boxed.swap();
    return boxed.value;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, CONSTRUCTOR_ATTACHMENT, "`Pair.swap` serves `Pair(u32)` and `Pair(u64)`");
    assert_one_error_at(&platform, CONSTRUCTOR_ATTACHMENT_ELSEWHERE, 20, "`Pair.swap` called on a `Boxed(u32)`");
}

#[test]
fn r185_receiver_not_a_place_is_a_temporary() {
    const TEMPORARY_RECEIVER: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.doubled := fn(reading: *Reading) -> s64 {
    return reading.value + reading.value;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    return sample().doubled();
};
";
    const ADDRESS_OF_A_VALUE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    let pointer := &sample();
    return pointer.value;
};
";
    const MUT_RECEIVER_ON_A_VALUE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.reset := fn(reading: *mut Reading) {
    reading.value = 0;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() {
    sample().reset();
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, TEMPORARY_RECEIVER, "`sample().doubled()` passes a temporary to a `*Reading` receiver");
    assert_one_error_at(&platform, ADDRESS_OF_A_VALUE, 13, "`&` written by hand over a call's value");
    assert_one_error_at(&platform, MUT_RECEIVER_ON_A_VALUE, 17, "a `*mut` receiver from a call's value");
}
