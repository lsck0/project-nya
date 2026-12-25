//! The brute-force overload oracle against cases worked out by hand from the requirements' text, and the two-pass
//! resolver of `frontend` against the same answers.

use fuzz::overloads::{Candidate, OverloadNode, OverloadSet, Resolution, overload_generate, overload_resolve};
use fuzz::targets::{overload_compare, overload_difference};
use harness::sim::Seed;

/// An expression of a hand case.
enum Written {
    Local(&'static str, &'static str),
    Mutable(&'static str, &'static str),
    Literal(u64),
    Call(&'static str, Vec<Written>),
}

use Written::{Call, Literal, Local, Mutable};

fn flatten(written: Written, nodes: &mut Vec<OverloadNode>) -> u32 {
    let local = |name: &str, type_text: &str, mutable| OverloadNode::Local {
        name: name.to_owned(),
        type_text: type_text.to_owned(),
        mutable,
    };
    let node = match written {
        Local(name, type_text) => local(name, type_text, false),
        Mutable(name, type_text) => local(name, type_text, true),
        Literal(value) => OverloadNode::Literal { value },
        Call(name, arguments) => OverloadNode::Call {
            name: name.to_owned(),
            arguments: arguments.into_iter().map(|argument| flatten(argument, nodes)).collect(),
        },
    };
    nodes.push(node);
    u32::try_from(nodes.len() - 1).expect("a hand case has a few nodes")
}

/// A case from its declarations, `Price.scale(*Price, u32) -> u32`, and its statement.
fn hand_set(declarations: &[&str], written: Written, expected: &str) -> OverloadSet {
    let candidate = |declaration: &&str| {
        let (head, result) = declaration.rsplit_once(" -> ").expect("a declaration has a result");
        let (name, parameters) = head.rsplit_once('(').expect("a declaration has parameters");
        let parameters = parameters.trim_end_matches(')').split(", ").filter(|text| !text.is_empty());
        Candidate {
            label: String::new(),
            name: name.to_owned(),
            parameters: parameters.enumerate().map(|(at, text)| (format!("value_{at}"), text.to_owned())).collect(),
            result: result.to_owned(),
            display: String::new(),
        }
    };
    let mut nodes = Vec::new();
    let root = flatten(written, &mut nodes);
    OverloadSet {
        candidates: declarations.iter().map(candidate).collect(),
        nodes,
        root,
        expected: (!expected.is_empty()).then(|| expected.to_owned()),
    }
}

/// The examples and rules of the requirements that this model can write, each answer worked out from the text.
fn hand_cases() -> Vec<(&'static str, OverloadSet, Resolution)> {
    let mut cases = Vec::new();
    let mut case = |name, declarations: &[&str], written, expected: &str, resolution| {
        cases.push((name, hand_set(declarations, written, expected), resolution));
    };
    let unique = |candidates: &[u32]| Resolution::Unique(candidates.to_vec());
    let error = |candidates: &[u32]| Resolution::Error { candidates: candidates.to_vec() };
    let call = |name, arguments: Vec<Written>| Call(name, arguments);
    let add = |left, right| Call("(_ + _)", vec![left, right]);
    let multiply = |left, right| Call("(_ * _)", vec![left, right]);
    let join = |left, right| Call("(_ <+> _)", vec![left, right]);
    let left_shift = |left, right| Call("(_ << _)", vec![left, right]);

    // R-186, calls by name.
    let by_width = ["pick(u32) -> u32", "pick(u64) -> u64"];
    let by_signed_width = ["pick(s32) -> s32", "pick(s64) -> s64"];
    case("R-186 a type picks its overload", &by_width, call("pick", vec![Local("a", "u64")]), "", unique(&[1]));
    case(
        "R-186 a u8 given by name to overloads over u32 and u64 is an error",
        &by_width,
        call("pick", vec![Local("a", "u8")]),
        "",
        error(&[0, 1]),
    );
    case("R-186 and an annotation picks", &by_width, call("pick", vec![Local("a", "u8")]), "u64", unique(&[1]));
    case(
        "R-186 a name with one declaration converts its arguments the same way",
        &["pick(u64) -> u64"],
        call("pick", vec![Local("a", "u8")]),
        "",
        unique(&[0]),
    );
    case(
        "R-186 a use that fits none names the candidates",
        &["pick(Price) -> u32", "pick(b8) -> u32", "weigh(u32) -> u32"],
        call("pick", vec![Local("a", "u32")]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-186 the number of arguments picks",
        &["pick(u32) -> u32", "pick(u32, u32) -> u32"],
        call("pick", vec![Local("a", "u32"), Local("b", "u32")]),
        "",
        unique(&[1]),
    );
    case(
        "R-186 a number of arguments no overload takes",
        &["pick(u32) -> u32", "pick(u32, u32) -> u32"],
        call("pick", vec![Local("a", "u32"), Local("b", "u32"), Local("c", "u32")]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-186 an untyped literal takes the type of its parameter in the one declaration that fits",
        &["pick(u8) -> u32", "pick(Price) -> u32"],
        call("pick", vec![Literal(5)]),
        "",
        unique(&[0]),
    );
    case(
        "R-186 an exact fit leaves no conversion to try",
        &["pick(u8) -> u8", "pick(u64) -> u64"],
        call("pick", vec![Local("a", "u8")]),
        "",
        unique(&[0]),
    );
    case(
        "R-186 widening crosses signedness only into a wider signed type",
        &["pick(u64) -> u64", "pick(s16) -> s16"],
        call("pick", vec![Local("a", "s16")]),
        "",
        unique(&[1]),
    );
    case(
        "R-031 a signed integer widens into no unsigned one",
        &["pick(u64) -> u64"],
        call("pick", vec![Local("a", "s16")]),
        "",
        error(&[0]),
    );
    case(
        "R-031 a u32 widens to an s64 but not to an s32",
        &["pick(s32) -> s32", "pick(s64) -> s64"],
        call("pick", vec![Local("a", "u32")]),
        "",
        unique(&[1]),
    );
    case(
        "R-031 a call by name never joins, and the second tier widens what it must",
        &["pick(u8, u8) -> u8", "pick(u16, u16) -> u16"],
        call("pick", vec![Local("a", "u8"), Local("b", "u16")]),
        "",
        unique(&[1]),
    );
    case(
        "R-186 widening counts for nothing between two overloads that both need it",
        &["pick(u16, u16) -> u16", "pick(u32, u32) -> u32"],
        call("pick", vec![Local("a", "u8"), Local("b", "u16")]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-185 a free call does not find an attached function",
        &["Price.scale(Price) -> u32"],
        call("scale", vec![Local("a", "Price")]),
        "",
        error(&[]),
    );
    case(
        "R-185 rat.heal(5) on a free function finds no attachment",
        &["heal(Price, u32) -> u32"],
        call(".heal", vec![Local("rat", "Price"), Literal(5)]),
        "",
        error(&[]),
    );

    // R-261, literals and their defaults.
    case("R-261 a literal defaults to s32", &by_signed_width, call("pick", vec![Literal(1)]), "", unique(&[0]));
    case(
        "R-282 a defaulted literal fits its default type or not at all",
        &by_width,
        call("pick", vec![Literal(1)]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-261 a literal s32 cannot hold fits s64 alone",
        &by_signed_width,
        call("pick", vec![Literal(1 << 31)]),
        "",
        unique(&[1]),
    );
    case(
        "R-261 no default for a literal s32 cannot hold",
        &["pick(s64) -> s64", "pick(u64) -> u64"],
        call("pick", vec![Literal(1 << 31)]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-261 an s8 does not hold 128",
        &["pick(s8) -> s8", "pick(s16) -> s16"],
        call("pick", vec![Literal(128)]),
        "",
        unique(&[1]),
    );
    case(
        "R-261 an s8 holds 127",
        &["pick(s8) -> s8", "pick(s16) -> s16"],
        call("pick", vec![Literal(127)]),
        "",
        error(&[0, 1]),
    );
    case("R-261 no u8 holds 256", &["pick(u8) -> u8"], call("pick", vec![Literal(256)]), "", error(&[0]));
    case(
        "R-261 only a u64 holds 2^63",
        &["pick(s64) -> s64", "pick(u64) -> u64"],
        call("pick", vec![Literal(1 << 63)]),
        "",
        unique(&[1]),
    );
    case(
        "R-282 a literal that tells nothing apart keeps its parameter's type",
        &["pick(s32, u64) -> u32", "pick(s64, u64) -> u32"],
        call("pick", vec![Literal(1), Literal(2)]),
        "",
        unique(&[0]),
    );
    case(
        "R-282 the literals default together",
        &["pick(s32, s64) -> u32", "pick(s64, s32) -> u32"],
        call("pick", vec![Literal(1), Literal(2)]),
        "",
        error(&[0, 1]),
    );
    let root_and_add =
        ["root(s32) -> s32", "root(s64) -> s64", "s32.(_ + _)(s32, s32) -> s32", "s64.(_ + _)(s64, s64) -> s64"];
    let roots = || add(call("root", vec![Literal(2)]), call("root", vec![Literal(3)]));
    case("R-282 root(2) + root(3) defaults both literals together", &root_and_add, roots(), "", unique(&[0, 0, 2]));
    case("R-282 the expected type picks before a default", &root_and_add, roots(), "s64", unique(&[1, 1, 3]));
    case(
        "R-282 an argument of a known type tells candidates apart, so none defaults",
        &["pick(u32, s32) -> u32", "pick(*u32, s64) -> u32"],
        call("pick", vec![Local("a", "*u32"), Literal(1)]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 a known type anywhere in the expression blocks every default",
        &[
            "read(u32) -> u8",
            "read(*u32) -> u16",
            "root(s32) -> s32",
            "root(s64) -> s64",
            "pair(u8, s32) -> u32",
            "pair(u8, s64) -> u32",
            "pair(u16, s32) -> u32",
            "pair(u16, s64) -> u32",
        ],
        call("pair", vec![call("read", vec![Local("a", "*u32")]), call("root", vec![Literal(1)])]),
        "",
        error(&[0, 1, 2, 3, 4, 5, 6, 7]),
    );
    let add_by_width = ["s32.(_ <+> _)(s32, s32) -> s32", "u64.(_ <+> _)(u64, u64) -> u64"];
    case("R-261 an operator over literals defaults", &add_by_width, join(Literal(1), Literal(2)), "", unique(&[0]));
    case("R-282 and the expected type picks it", &add_by_width, join(Literal(1), Literal(2)), "u64", unique(&[1]));
    case(
        "R-261 an operator over literals no s32 overload serves",
        &["u32.(_ <+> _)(u32, u32) -> u32", "u64.(_ <+> _)(u64, u64) -> u64"],
        join(Literal(1), Literal(2)),
        "",
        error(&[0, 1]),
    );

    // R-192, the candidates of an operator.
    let std_add = [
        "u8.(_ + _)(u8, u8) -> u8",
        "u16.(_ + _)(u16, u16) -> u16",
        "u32.(_ + _)(u32, u32) -> u32",
        "s16.(_ + _)(s16, s16) -> s16",
        "u64.(_ + _)(u64, u64) -> u64",
        "s8.(_ + _)(s8, s8) -> s8",
        "s32.(_ + _)(s32, s32) -> s32",
        "s64.(_ + _)(s64, s64) -> s64",
    ];
    case("R-192 count + 1 meets only u32.(_ + _)", &std_add, add(Local("count", "u32"), Literal(1)), "", unique(&[2]));
    case(
        "R-192 the error of count + 300 names only what the known operand brings",
        &std_add,
        add(Local("count", "u8"), Literal(300)),
        "",
        error(&[0]),
    );
    let by_count = ["Price.(_ * _)(Price, s64) -> Price", "(_ * _)(s64, Price) -> Price"];
    case(
        "R-192 3 * price takes the free operator",
        &by_count,
        multiply(Literal(3), Local("price", "Price")),
        "",
        unique(&[1]),
    );
    case(
        "R-192 price * 3 takes the attached operator",
        &by_count,
        multiply(Local("price", "Price"), Literal(3)),
        "",
        unique(&[0]),
    );
    case(
        "R-192 a free and an attached operator over one operand tuple",
        &["Price.(_ + _)(Price, Price) -> Price", "(_ + _)(Price, Price) -> Price"],
        add(Local("a", "Price"), Local("b", "Price")),
        "",
        error(&[0, 1]),
    );
    case(
        "R-192 the second operand brings its attachments",
        &["Price.(_ <+> _)(u32, Price) -> Price"],
        join(Local("count", "u32"), Local("price", "Price")),
        "",
        unique(&[0]),
    );
    case(
        "R-192 an operand of type *T brings T's attachments",
        &["Price.(_ <+> _)(Price, u32) -> Price"],
        join(Local("price", "*Price"), Local("count", "u32")),
        "",
        unique(&[0]),
    );
    case(
        "R-192 an operator of a type no operand has is no candidate",
        &["u64.(_ <+> _)(Price, u32) -> Price"],
        join(Local("price", "Price"), Local("count", "u32")),
        "",
        error(&[]),
    );
    case(
        "R-192 an operator of words",
        &["Price.(raise _ by _)(Price, u8) -> Price"],
        call("(raise _ by _)", vec![Local("price", "Price"), Literal(4)]),
        "",
        unique(&[0]),
    );
    case(
        "R-192 a prefix operator",
        &["Price.(-_)(Price) -> Price", "s32.(-_)(s32) -> s32"],
        call("(-_)", vec![Local("price", "Price")]),
        "",
        unique(&[0]),
    );
    case(
        "R-282 one operand is no pair of scalars, so the second tier widens it",
        &["(_!)(u32) -> u32"],
        call("(_!)", vec![Local("a", "u8")]),
        "",
        unique(&[0]),
    );

    // R-031, R-192, the join of two operands.
    let (small, wide) = (|| Local("small", "u8"), || Local("wide", "u16"));
    case("R-192 small + wide is u16.(_ + _)", &std_add, add(small(), wide()), "", unique(&[1]));
    case("R-192 wide + small is u16.(_ + _)", &std_add, add(wide(), small()), "", unique(&[1]));
    case("R-031 a u8 joins an s16", &std_add, add(small(), Local("b", "s16")), "", unique(&[3]));
    case("R-031 an s64 takes a u32 in", &std_add, add(Local("a", "s64"), Local("b", "u32")), "", unique(&[7]));
    case("R-031 a u64 and an s64 do not join", &std_add, add(Local("a", "u64"), Local("b", "s64")), "", error(&[4, 7]));
    case(
        "R-192 u8 + s8 is an error, (_ + _) over two s32 declared too",
        &[
            "u8.(_ + _)(u8, u8) -> u8",
            "s8.(_ + _)(s8, s8) -> s8",
            "s32.(_ + _)(s32, s32) -> s32",
            "(_ + _)(s32, s32) -> s32",
        ],
        add(small(), Local("b", "s8")),
        "",
        error(&[0, 1, 3]),
    );
    case(
        "R-192 only an operator over exactly a u8 and an s8 takes them",
        &["(_ <+> _)(u8, s8) -> s32", "s8.(_ <+> _)(s8, s8) -> s8"],
        join(small(), Local("b", "s8")),
        "",
        unique(&[0]),
    );
    case(
        "R-282 an operator over exactly the two types fits before they join",
        &["(_ <+> _)(u8, u16) -> u8", "u16.(_ <+> _)(u16, u16) -> u16"],
        join(small(), wide()),
        "",
        unique(&[0]),
    );
    case(
        "R-192 a u8 and a u16 reach an operator over a third type where none closer takes them",
        &["(_ <+> _)(u64, u64) -> u64"],
        join(small(), wide()),
        "",
        unique(&[0]),
    );
    case(
        "R-282 so do two operands of one type",
        &["(_ <+> _)(u64, u64) -> u64"],
        join(Local("a", "u32"), Local("b", "u32")),
        "",
        unique(&[0]),
    );
    case(
        "R-282 two u8 over a free operator on two u32 alone take it",
        &["(_ <+> _)(u32, u32) -> u32"],
        join(small(), Local("b", "u8")),
        "",
        unique(&[0]),
    );
    case(
        "R-192 the operator over exactly two u8 is the closer one",
        &["(_ <+> _)(u32, u32) -> u32", "u8.(_ <+> _)(u8, u8) -> u8"],
        join(small(), Local("b", "u8")),
        "",
        unique(&[1]),
    );
    case(
        "R-192 the operator over the joined type is closer than one over a third",
        &["(_ <+> _)(u32, u32) -> u32", "u16.(_ <+> _)(u16, u16) -> u16"],
        join(small(), wide()),
        "",
        unique(&[1]),
    );
    case(
        "R-282 the second tier chooses between no two operators that widen two u8",
        &["(_ <+> _)(u16, u16) -> u16", "(_ <+> _)(u32, u32) -> u32"],
        join(small(), Local("b", "u8")),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 two types that join neither way never widen in the second tier either",
        &["(_ <+> _)(s32, s32) -> s32"],
        join(small(), Local("b", "s8")),
        "",
        error(&[0]),
    );
    case(
        "R-282 nor do they read through a pointer",
        &["(_ <+> _)(s128, s128) -> s128"],
        join(Local("a", "*u64"), Local("b", "s64")),
        "",
        error(&[0]),
    );
    case(
        "R-282 an operand beside a literal converts as an argument does",
        &["(_ <+> _)(u64, u64) -> u64"],
        join(Local("a", "u32"), Literal(1)),
        "",
        unique(&[0]),
    );
    case(
        "R-282 beside a struct the second tier widens an operand",
        &["Price.(_ * _)(Price, s64) -> Price"],
        multiply(Local("price", "Price"), Local("count", "u32")),
        "",
        unique(&[0]),
    );
    let product = ["u32.(_ * _)(u32, u32) -> u32", "u64.(_ * _)(u64, u64) -> u64"];
    case(
        "R-031 let t: u64 = a * b over two u32 multiplies as u32, then widens",
        &product,
        multiply(Local("a", "u32"), Local("b", "u32")),
        "u64",
        unique(&[0]),
    );
    case(
        "R-192 total * 10 + digit over a u32 and a u8",
        &["u32.(_ * _)(u32, u32) -> u32", "u32.(_ + _)(u32, u32) -> u32", "u8.(_ + _)(u8, u8) -> u8"],
        add(multiply(Local("total", "u32"), Literal(10)), Local("digit", "u8")),
        "",
        unique(&[0, 1]),
    );
    case(
        "R-283 total + value over a u64 and a *u32 joins u64",
        &std_add,
        add(Local("total", "u64"), Local("value", "*u32")),
        "",
        unique(&[4]),
    );
    case(
        "R-283 a *mut T and a *T operand join as *T",
        &["(_ <+> _)(*Price, *Price) -> u32"],
        join(Local("a", "*mut Price"), Local("b", "*Price")),
        "",
        unique(&[0]),
    );
    case(
        "R-282 an operand whose set holds several types fits only exactly",
        &["root(u32) -> u32", "root(u64) -> u64", "u32.(_ * _)(u32, u32) -> u32", "u64.(_ * _)(u64, u64) -> u64"],
        multiply(call("root", vec![Literal(2)]), Local("x", "u32")),
        "",
        unique(&[0, 2]),
    );
    case(
        "R-282 beside a set of several types the other operand widens to each",
        &["root(u32) -> u32", "root(u64) -> u64", "u32.(_ * _)(u32, u32) -> u32", "u64.(_ * _)(u64, u64) -> u64"],
        multiply(call("root", vec![Literal(2)]), Local("x", "u16")),
        "",
        error(&[0, 1, 2, 3]),
    );

    // R-192, R-282, what a literal brings and what converts beside it.
    let price = || Local("price", "Price");
    case(
        "R-192 1 * price finds a u32.(_ * _) over a u32 and a Price",
        &["u32.(_ * _)(u32, u32) -> u32", "u32.(_ * _)(u32, Price) -> Price"],
        multiply(Literal(1), price()),
        "",
        unique(&[1]),
    );
    case(
        "R-192 price * 1 finds an operator of its second operand's class",
        &["s16.(_ * _)(Price, s16) -> Price"],
        multiply(price(), Literal(1)),
        "",
        unique(&[0]),
    );
    case(
        "R-192 an operator a literal alone brings is never named where nothing fits",
        &["Price.(_ * _)(Price, Price) -> Price", "u32.(_ * _)(u32, b8) -> Price"],
        multiply(Literal(1), price()),
        "",
        error(&[0]),
    );
    case(
        "R-192 an operator a literal alone brings fits exactly or not at all",
        &["u32.(_ * _)(u32, *Price) -> Price"],
        multiply(Literal(1), Local("price", "*mut Price")),
        "",
        error(&[]),
    );
    case(
        "R-192 while one the known operand brings converts",
        &["Price.(_ * _)(u32, *Price) -> Price"],
        multiply(Literal(1), Local("price", "*mut Price")),
        "",
        unique(&[0]),
    );
    case(
        "R-192 a u8 beside a literal does not widen into the u16 operator the literal brings",
        &["u16.(_ <+> _)(u16, u16) -> u16"],
        join(small(), Literal(1)),
        "",
        error(&[]),
    );
    case(
        "R-282 an exact fit a literal brings leaves the second tier untried",
        &["(_ <+> _)(u16, u16) -> u16", "u32.(_ <+> _)(u8, u32) -> u32"],
        join(small(), Literal(1)),
        "",
        unique(&[1]),
    );
    case(
        "R-261 the operators a literal brings default like any",
        &["u64.(_ * _)(u64, Price) -> Price", "s32.(_ * _)(s32, Price) -> Price"],
        multiply(Literal(1), price()),
        "",
        unique(&[1]),
    );
    case(
        "R-186 several operators a literal brings fit, and the error names them",
        &["u64.(_ * _)(u64, Price) -> Price", "u32.(_ * _)(u32, Price) -> Price"],
        multiply(Literal(1), price()),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 widening beside a literal chooses between no overloads",
        &["(_ <+> _)(u16, u16) -> u16", "(_ <+> _)(u32, u32) -> u32"],
        join(small(), Literal(1)),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 beside a literal an exact fit still comes first",
        &["(_ <+> _)(u16, u16) -> u16", "(_ <+> _)(u8, u8) -> u8"],
        join(small(), Literal(1)),
        "",
        unique(&[1]),
    );
    case(
        "R-282 exactly the two types, passed by &, before they join",
        &["u16.(_ <+> _)(u16, u16) -> u16", "(_ <+> _)(*u8, *u16) -> u8"],
        join(small(), wide()),
        "",
        unique(&[1]),
    );
    case(
        "R-283 a *mut T and a *T fit an operator over exactly them before they join",
        &["(_ <+> _)(*Price, *Price) -> u32", "(_ <+> _)(*mut Price, *Price) -> u32"],
        join(Local("a", "*mut Price"), Local("b", "*Price")),
        "",
        unique(&[1]),
    );

    // R-116, shifts.
    let shifts = [
        "u8.(_ << _)(u8, u8) -> u8",
        "u8.(_ << _)(u8, u32) -> u8",
        "u32.(_ << _)(u32, u8) -> u32",
        "u32.(_ << _)(u32, u32) -> u32",
        "u32.(_ << _)(u32, u64) -> u32",
        "u64.(_ << _)(u64, u8) -> u64",
        "u64.(_ << _)(u64, u32) -> u64",
        "u64.(_ << _)(u64, u64) -> u64",
    ];
    let count = |type_text| Local("n", type_text);
    case("R-116 x << n of a u32 by a u64", &shifts, left_shift(Local("x", "u32"), count("u64")), "", unique(&[4]));
    case("R-116 x << n of a u64 by a u8", &shifts, left_shift(Local("x", "u64"), count("u8")), "", unique(&[5]));
    case("R-116 x << 3 shifts by a u32", &shifts, left_shift(Local("x", "u32"), Literal(3)), "", unique(&[3]));
    case(
        "R-116 a literal count takes the left type, which must hold it",
        &shifts,
        left_shift(Local("x", "u8"), Literal(256)),
        "",
        error(&[0, 1]),
    );
    case("R-116 let mask: u64 = 1 << n", &shifts, left_shift(Literal(1), count("u32")), "u64", unique(&[6]));
    case("R-116 let mask: u32 = 1 << n by a u64", &shifts, left_shift(Literal(1), count("u64")), "u32", unique(&[4]));
    case("R-116 1 << n with nothing expected", &shifts, left_shift(Literal(1), count("u32")), "", error(&[1, 3, 6]));
    case(
        "R-116 1 << n takes no default",
        &["s32.(_ << _)(s32, u8) -> s32", "u32.(_ << _)(u32, u8) -> u32"],
        left_shift(Literal(1), count("u8")),
        "",
        error(&[0, 1]),
    );
    case("R-116 let mask: u32 = 1 << 3", &shifts, left_shift(Literal(1), Literal(3)), "u32", unique(&[3]));
    case(
        "R-282 a shift's right operand widens in the second tier",
        &["u32.(_ >> _)(u32, u64) -> u32"],
        call("(_ >> _)", vec![Local("x", "u32"), count("u8")]),
        "",
        unique(&[0]),
    );
    case(
        "R-282 a shift's left operand never widens",
        &["(_ >> _)(u64, u8) -> u64"],
        call("(_ >> _)", vec![Local("x", "u32"), count("u8")]),
        "",
        error(&[0]),
    );
    case(
        "R-282 a shift's left operand keeps its type beside a literal too",
        &["(_ << _)(u64, u32) -> u64"],
        left_shift(Local("x", "u32"), Literal(3)),
        "",
        error(&[0]),
    );
    case(
        "R-116 a u8 holds the literal count 255",
        &shifts,
        left_shift(Local("x", "u8"), Literal(255)),
        "",
        unique(&[0]),
    );
    case(
        "R-283 a *u32 shifted by a literal is read, and the count is a u32",
        &shifts,
        left_shift(Local("x", "*u32"), Literal(3)),
        "",
        unique(&[3]),
    );
    case(
        "R-283 a *mut T passes where a shift wants a *T",
        &["u32.(_ << _)(*u32, u8) -> u32"],
        left_shift(Local("x", "*mut u32"), count("u8")),
        "",
        unique(&[0]),
    );
    case(
        "R-031 a signed count widens into no unsigned one",
        &["u32.(_ << _)(u32, u16) -> u32"],
        left_shift(Local("x", "u32"), count("s8")),
        "",
        error(&[0]),
    );
    case(
        "R-116 beside a struct a literal count takes its parameter's type",
        &["Price.(_ << _)(Price, u8) -> Price"],
        left_shift(price(), Literal(3)),
        "",
        unique(&[0]),
    );
    case(
        "R-261 which must hold it",
        &["Price.(_ << _)(Price, u8) -> Price"],
        left_shift(price(), Literal(300)),
        "",
        error(&[0]),
    );
    case(
        "R-116 beside a struct a literal count fits the one parameter that holds it",
        &["Price.(_ << _)(Price, u8) -> Price", "Price.(_ << _)(Price, u16) -> Price"],
        left_shift(price(), Literal(300)),
        "",
        unique(&[1]),
    );
    case(
        "R-282 beside a struct a literal count defaults",
        &["Price.(_ << _)(Price, u32) -> Price", "Price.(_ << _)(Price, s32) -> Price"],
        left_shift(price(), Literal(3)),
        "",
        unique(&[1]),
    );
    case(
        "R-282 beside a struct a count widens in the second tier",
        &["Price.(_ << _)(Price, u32) -> Price"],
        left_shift(price(), count("u8")),
        "",
        unique(&[0]),
    );
    case(
        "R-116 1 << n with nothing expected names the one shift that fits",
        &["u64.(_ << _)(u64, u64) -> u64", "u64.(_ << _)(u64, u8) -> u64"],
        left_shift(Literal(1), count("u64")),
        "",
        error(&[0]),
    );
    case(
        "R-282 let mask: u64 = 1 << n over one shift of a u32 converts its result",
        &["u32.(_ << _)(u32, u8) -> u32"],
        left_shift(Literal(1), count("u8")),
        "u64",
        unique(&[0]),
    );
    let picks = |more: &[&'static str]| -> Vec<&'static str> { shifts.iter().chain(more).copied().collect() };
    case(
        "R-116 below another use 1 << n takes its type from that use",
        &picks(&["pick(u64) -> u64"]),
        call("pick", vec![left_shift(Literal(1), count("u32"))]),
        "",
        unique(&[6, 8]),
    );
    case(
        "R-116 below an operator 1 << n takes its type from that use",
        &picks(&["u32.(_ <+> _)(u32, u32) -> u32"]),
        join(left_shift(Literal(1), count("u64")), Local("x", "u32")),
        "",
        unique(&[4, 8]),
    );
    case(
        "R-282 1 << n below a use that takes several of its types",
        &picks(&["pick(u32) -> u32", "pick(u64) -> u64"]),
        call("pick", vec![left_shift(Literal(1), count("u32"))]),
        "",
        error(&[3, 6, 8, 9]),
    );
    case(
        "R-282 below another use a shifted literal defaults like any",
        &["s32.(_ << _)(s32, u8) -> s32", "u32.(_ << _)(u32, u8) -> u32", "pick(s32) -> s32", "pick(u32) -> u32"],
        call("pick", vec![left_shift(Literal(1), count("u8"))]),
        "",
        unique(&[0, 2]),
    );

    // R-185, receivers.
    let by_value = ["Price.scale(Price) -> u32"];
    let by_reading = ["Price.scale(*Price) -> u32"];
    let by_writing = ["Price.scale(*mut Price) -> u32"];
    let scale = |receiver| Call(".scale", vec![receiver]);
    case("R-185 a value receiver from a local", &by_value, scale(Local("a", "Price")), "", unique(&[0]));
    case("R-185 a value receiver from a mut local", &by_value, scale(Mutable("a", "Price")), "", unique(&[0]));
    case("R-283 a value receiver read from a *T", &by_value, scale(Local("a", "*Price")), "", unique(&[0]));
    case("R-283 a value receiver read from a *mut T", &by_value, scale(Local("a", "*mut Price")), "", unique(&[0]));
    case("R-185 a *T receiver takes & of a local", &by_reading, scale(Local("a", "Price")), "", unique(&[0]));
    case("R-185 a *T receiver takes & of a mut local", &by_reading, scale(Mutable("a", "Price")), "", unique(&[0]));
    case("R-185 a *T receiver from a *T", &by_reading, scale(Local("a", "*Price")), "", unique(&[0]));
    case("R-283 a *T receiver from a *mut T", &by_reading, scale(Local("a", "*mut Price")), "", unique(&[0]));
    case("R-282 a *mut T receiver names the immutable local", &by_writing, scale(Local("a", "Price")), "", error(&[]));
    case(
        "R-185 a *mut T receiver takes &mut of a mut local",
        &by_writing,
        scale(Mutable("a", "Price")),
        "",
        unique(&[0]),
    );
    case(
        "R-282 a *mut T receiver names the *T that only reads",
        &by_writing,
        scale(Local("a", "*Price")),
        "",
        error(&[]),
    );
    case("R-185 a *mut T receiver from a *mut T", &by_writing, scale(Local("a", "*mut Price")), "", unique(&[0]));
    case("R-185 a value receiver from a literal", &["s32.scale(s32) -> u32"], scale(Literal(5)), "", unique(&[0]));
    case("R-185 a *T receiver from a literal", &["s32.scale(*s32) -> u32"], scale(Literal(5)), "", unique(&[0]));
    case("R-185 a *mut T receiver from a literal", &["s32.scale(*mut s32) -> u32"], scale(Literal(5)), "", error(&[]));
    case("R-261 its default finds its functions", &["u32.scale(u32) -> u32"], scale(Literal(5)), "", error(&[]));
    case(
        "R-261 a literal receiver defaults",
        &["u32.scale(u32) -> u32", "s32.scale(s32) -> s32"],
        scale(Literal(5)),
        "",
        unique(&[1]),
    );
    case(
        "R-185 a call result is materialized for a *T receiver",
        &["make(u32) -> Price", "Price.scale(*Price) -> u32"],
        scale(call("make", vec![Literal(1)])),
        "",
        unique(&[0, 1]),
    );
    case(
        "R-185 a call result gives no *mut T",
        &["make(u32) -> Price", "Price.scale(*mut Price) -> u32"],
        scale(call("make", vec![Literal(1)])),
        "",
        error(&[]),
    );
    case(
        "R-185 a receiver by value and by pointer both fit",
        &["Price.scale(Price) -> u32", "Price.scale(*Price) -> u32"],
        scale(Local("a", "Price")),
        "",
        error(&[0, 1]),
    );
    case(
        "R-192 an argument after the receiver gets no &",
        &["Price.compare(*Price, *Price) -> b8"],
        call(".compare", vec![Local("a", "Price"), Local("b", "Price")]),
        "",
        error(&[0]),
    );
    case(
        "R-185 a call through a receiver finds only its type's attachments",
        &["u8.scale(u8) -> u8", "u16.scale(u16) -> u16"],
        scale(Local("a", "u8")),
        "",
        unique(&[0]),
    );
    case(
        "R-185 corner.origin() on an associated function finds no attachment",
        &["Price.origin(u32) -> Price"],
        call(".origin", vec![Local("corner", "Price")]),
        "",
        error(&[]),
    );
    case(
        "R-185 an associated function is called through the type",
        &["Price.origin(u32) -> Price"],
        call("Price.origin", vec![Local("a", "u32")]),
        "",
        unique(&[0]),
    );
    case(
        "R-185 a receiver passes over an associated function of the name",
        &["Price.scale(u32, b8) -> u32", "Price.scale(Price, u32) -> u32"],
        call(".scale", vec![Local("a", "Price"), Local("b", "b8")]),
        "",
        error(&[1]),
    );

    // R-192, R-283, pointers as arguments and operands.
    case(
        "R-192 a call's argument gets no automatic &",
        &["pick(*Price) -> u32"],
        call("pick", vec![Local("a", "Price")]),
        "",
        error(&[0]),
    );
    case(
        "R-283 a *T argument is read where a T is wanted",
        &["pick(Price) -> u32"],
        call("pick", vec![Local("a", "*Price")]),
        "",
        unique(&[0]),
    );
    case(
        "R-283 a *mut T argument passes where a *T is wanted",
        &["pick(*Price) -> u32"],
        call("pick", vec![Local("a", "*mut Price")]),
        "",
        unique(&[0]),
    );
    case(
        "R-282 a *T argument only reads, and the error names it",
        &["pick(*mut Price) -> u32"],
        call("pick", vec![Local("a", "*Price")]),
        "",
        error(&[]),
    );
    case(
        "R-283 the read is first tier, so T and *T both fit a *T",
        &["pick(Price) -> u32", "pick(*Price) -> u32"],
        call("pick", vec![Local("a", "*Price")]),
        "",
        error(&[0, 1]),
    );
    let writes_left = ["Price.(_ <+> _)(*mut Price, *Price) -> u32"];
    let operands = |left| join(left, Local("b", "Price"));
    case(
        "R-192 an operand passes as &mut of a mut local",
        &writes_left,
        operands(Mutable("a", "Price")),
        "",
        unique(&[0]),
    );
    case("R-192 an operand that must be let mut", &writes_left, operands(Local("a", "Price")), "", error(&[]));
    case("R-192 a *mut T operand passes itself", &writes_left, operands(Local("a", "*mut Price")), "", unique(&[0]));
    case(
        "R-192 5 <+> value needs no &",
        &["u32.(_ <+> _)(*u32, *u32) -> b8"],
        join(Literal(5), Local("a", "u32")),
        "",
        unique(&[0]),
    );

    // R-282, reading and writing pairs.
    let views = ["Price.view(*Price) -> *Price", "Price.view(*mut Price) -> *mut Price"];
    let view = |receiver| Call(".view", vec![receiver]);
    let mutable = || Mutable("a", "Price");
    case("R-282 a pair resolves to the reading one", &views, view(mutable()), "", unique(&[0]));
    case("R-282 a place that demands writing", &views, view(mutable()), "*mut Price", unique(&[1]));
    case("R-282 a place that reads", &views, view(mutable()), "*Price", unique(&[0]));
    case("R-282 a place both of a pair fit", &views, view(mutable()), "Price", unique(&[0]));
    case("R-282 an immutable local fits the reading one", &views, view(Local("a", "Price")), "", unique(&[0]));
    case("R-186 a *mut T fits the writing one exactly", &views, view(Local("a", "*mut Price")), "", unique(&[1]));
    case(
        "R-282 where both give one type it is the reading one",
        &["Price.view(*mut Price) -> u32", "Price.view(*Price) -> u32"],
        view(mutable()),
        "u32",
        unique(&[1]),
    );
    case(
        "R-282 a parameter demands writing",
        &[views[0], views[1], "bump(*mut Price) -> u32"],
        call("bump", vec![view(mutable())]),
        "",
        unique(&[1, 2]),
    );
    case(
        "R-282 a *mut operand on a pair takes the writing one",
        &["(_ <+> _)(*Price, b8) -> u32", "(_ <+> _)(*mut Price, b8) -> u32"],
        join(Local("a", "*mut Price"), Local("b", "b8")),
        "",
        unique(&[1]),
    );
    case(
        "R-282 a u32 parameter reads through a *u32 and a *mut u32 alike",
        &["u32.view(*u32) -> *u32", "u32.view(*mut u32) -> *mut u32", "pay(u32) -> u32"],
        call("pay", vec![view(Mutable("a", "u32"))]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 an operator's parameter both of a pair fit",
        &[views[0], views[1], "Price.(_ <+> _)(Price, u32) -> u32"],
        join(view(mutable()), Local("b", "u32")),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 a receiver's parameter both of a pair fit",
        &[views[0], views[1], "Price.scale(Price) -> u32"],
        scale(view(mutable())),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 a parameter both of a pair fit with one result takes the reading one",
        &["Price.view(*mut Price) -> *Price", "Price.view(*Price) -> *Price", "pay(Price) -> u32"],
        call("pay", vec![view(mutable())]),
        "",
        unique(&[1, 2]),
    );
    case(
        "R-282 a parameter only the reading one fits exactly",
        &[views[0], views[1], "pay(*Price) -> u32"],
        call("pay", vec![view(mutable())]),
        "",
        unique(&[0, 2]),
    );
    case(
        "R-282 a parameter over a pair whose value is a *mut pointer",
        &[views[0], views[1], "pay(Price) -> u32"],
        call("pay", vec![view(Local("a", "*mut Price"))]),
        "",
        unique(&[1, 2]),
    );
    case(
        "R-282 the error at a pair names every other node where the derivations differ",
        &[views[0], views[1], "pay(Price, s32) -> u32", "pay(Price, s64) -> u32"],
        call("pay", vec![view(mutable()), Literal(1)]),
        "",
        error(&[0, 1, 2, 3]),
    );
    case(
        "R-282 a pair over a pair reads twice",
        &[views[0], views[1], "bump(*mut Price) -> u32", "bump(*Price) -> u32"],
        call("bump", vec![view(mutable())]),
        "",
        unique(&[0, 3]),
    );
    case(
        "R-282 a pair resolves before any literal defaults",
        &[
            "Price.at(*mut Price, s32) -> *mut u32",
            "Price.at(*mut Price, s64) -> *mut u32",
            "Price.at(*Price, s32) -> *u32",
            "Price.at(*Price, s64) -> *u32",
        ],
        call(".at", vec![mutable(), Literal(1)]),
        "",
        unique(&[2]),
    );
    let both_mutable = || join(mutable(), Mutable("b", "Price"));
    case(
        "R-282 of more than two the one that reads wherever another writes",
        &[
            "(_ <+> _)(*mut Price, *Price) -> u32",
            "(_ <+> _)(*Price, *mut Price) -> u32",
            "(_ <+> _)(*Price, *Price) -> u32",
        ],
        both_mutable(),
        "",
        unique(&[2]),
    );
    case(
        "R-282 two that each read where the other writes",
        &["(_ <+> _)(*mut Price, *Price) -> u32", "(_ <+> _)(*Price, *mut Price) -> u32"],
        both_mutable(),
        "",
        error(&[0, 1]),
    );

    // R-282, the second tier per node, the expected type and derivations.
    case(
        "R-282 a conversion deep in one argument never changes the choice at the root",
        &["inner(u64) -> u32", "pick(u32) -> u32", "pick(u64) -> u64"],
        call("pick", vec![call("inner", vec![Local("a", "u8")])]),
        "",
        unique(&[0, 1]),
    );
    case(
        "R-282 an argument of several types does not convert",
        &["inner(s32) -> u8", "inner(s64) -> u16", "pick(u32) -> u32"],
        call("pick", vec![call("inner", vec![Literal(1)])]),
        "",
        error(&[2]),
    );
    case(
        "R-282 the expected type is in no member of a set of one, which converts",
        &["pick(u8) -> u32", "pick(u16) -> u16"],
        call("pick", vec![Local("a", "u8")]),
        "s64",
        unique(&[0]),
    );
    case(
        "R-282 the expected type is in no member of a set of several",
        &["pick(s32) -> u8", "pick(s64) -> u16", "pick(b8) -> u32"],
        call("pick", vec![Literal(1)]),
        "u64",
        error(&[0, 1]),
    );
    case(
        "R-031 a u64 result does not narrow into a u32",
        &["pick(u8) -> u64", "pick(u16) -> u32"],
        call("pick", vec![Local("a", "u8")]),
        "u32",
        error(&[0]),
    );
    case(
        "R-283 a *T result is read into a T",
        &["pick(u8) -> *Price"],
        call("pick", vec![Local("a", "u8")]),
        "Price",
        unique(&[0]),
    );
    case(
        "R-283 a *mut T result passes where a *T is expected",
        &["pick(u8) -> *mut Price"],
        call("pick", vec![Local("a", "u8")]),
        "*Price",
        unique(&[0]),
    );
    case(
        "R-283 nothing converts a *T to a *mut T",
        &["pick(u8) -> *Price"],
        call("pick", vec![Local("a", "u8")]),
        "*mut Price",
        error(&[0]),
    );
    case(
        "R-282 one candidate reached by two choices below it names those",
        &["inner(u32) -> u64", "inner(u64) -> u64", "pick(u64) -> u64"],
        call("pick", vec![call("inner", vec![Literal(1)])]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 the candidates of every node where the derivations differ",
        &["inner(u32) -> u32", "inner(u64) -> u64", "pick(u32) -> b8", "pick(u64) -> b8", "last(b8) -> b8"],
        call("last", vec![call("pick", vec![call("inner", vec![Literal(1)])])]),
        "",
        error(&[0, 1, 2, 3]),
    );
    case(
        "R-282 a parameter's type picks among the results below it",
        &["origin(s32) -> Price", "origin(s64) -> u32", "place(Price) -> u32"],
        call("place", vec![call("origin", vec![Literal(1)])]),
        "",
        unique(&[0, 2]),
    );
    case(
        "R-282 every node nothing fits is an error of its own, and the node over them says nothing more",
        &["left(b8) -> u32", "right(b8) -> u32", "pick(u32, u32) -> u32"],
        call("pick", vec![call("left", vec![Local("a", "u32")]), call("right", vec![Local("a", "u32")])]),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 (p * c) + (c * p) is two errors",
        &["Price.(_ * _)(Price, b8) -> Price", "u32.(_ * _)(u32, u32) -> u32", "Price.(_ + _)(Price, Price) -> Price"],
        add(multiply(price(), Local("c", "u32")), multiply(Local("c", "u32"), price())),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 nodes nothing fits at two depths",
        &["left(b8) -> u32", "right(b8) -> u32", "wrap(u32) -> u32", "pick(u32, u32) -> u32"],
        call(
            "pick",
            vec![call("wrap", vec![call("left", vec![Local("a", "u32")])]), call("right", vec![Local("a", "u32")])],
        ),
        "",
        error(&[0, 1]),
    );
    case(
        "R-282 a node whose only fit needs a *mut adds no candidate to another's",
        &["Price.bump(*mut Price) -> u32", "right(b8) -> u32", "pick(u32, u32) -> u32"],
        call("pick", vec![call(".bump", vec![price()]), call("right", vec![Local("a", "u32")])]),
        "",
        error(&[1]),
    );
    case(
        "R-282 a node whose arguments resolve is the one error beside a sibling that fits",
        &["left(u32) -> u32", "right(b8) -> u32", "pick(u32, u32) -> u32"],
        call("pick", vec![call("left", vec![Local("a", "u32")]), call("right", vec![Local("a", "u32")])]),
        "",
        error(&[1]),
    );
    cases
}

#[test]
fn the_generator_draws_shifts_and_never_folds_one() {
    const CASES: u64 = 2_000;
    let mut shifted = 0;
    for seed in 0..CASES {
        let set = overload_generate(Seed(seed)).set;
        let is_literal = |node: u32| matches!(set.nodes[node as usize], OverloadNode::Literal { .. });
        let shifts: Vec<&Vec<u32>> = set
            .nodes
            .iter()
            .filter_map(|node| match node {
                OverloadNode::Call { name, arguments } if name == "(_ << _)" || name == "(_ >> _)" => Some(arguments),
                OverloadNode::Call { .. } | OverloadNode::Local { .. } | OverloadNode::Literal { .. } => None,
            })
            .collect();
        for arguments in &shifts {
            assert!(
                !arguments.iter().all(|&argument| is_literal(argument)),
                "seed {seed} shifts a literal by a literal"
            );
        }
        shifted += u64::from(!shifts.is_empty());
    }
    assert!(shifted * 10 >= CASES, "{shifted} of {CASES} cases hold a shift");
}

#[test]
fn the_oracle_answers_the_requirements_own_cases() {
    for (name, set, expected) in hand_cases() {
        assert_eq!(overload_resolve(&set), expected, "{name}");
    }
}

/// Whether the statement is a shift of literals alone, which folds and calls nothing, R-261.
fn folds(set: &OverloadSet) -> bool {
    let is_literal = |&argument: &u32| matches!(set.nodes[argument as usize], OverloadNode::Literal { .. });
    match &set.nodes[set.root as usize] {
        OverloadNode::Call { name, arguments } => name == "(_ << _)" && arguments.iter().all(is_literal),
        OverloadNode::Local { .. } | OverloadNode::Literal { .. } => false,
    }
}

#[test]
fn the_two_pass_resolver_answers_the_requirements_own_cases() {
    let wrong: Vec<String> = hand_cases()
        .into_iter()
        .filter(|(_, set, _)| !folds(set))
        .filter_map(|(name, set, expected)| Some(format!("{name}: {}", overload_difference(&set, &expected)?)))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Seeds of the generator whose errors once named other candidates than the oracle's: an operand of several types beside
/// a scalar neither widens to, and the last a writing chain of calls that a reading one stands for.
#[test]
fn the_two_resolvers_agree_on_the_seeds_once_wrong() {
    let wrong: Vec<String> = [319_496, 385_866, 560_570, 682_508, 730_855, 877_280, 365_905]
        .into_iter()
        .filter_map(|seed| {
            let set = overload_generate(Seed(seed)).set;
            Some(format!("seed {seed}: {}", overload_difference(&set, &overload_resolve(&set))?))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// How many cases a plain run compares; the seeded budget is the tier's own.
const CASES: u64 = 2_000;

#[test]
fn the_two_overload_resolvers_agree_on_choices_and_named_candidates() {
    let mut solutions = 0;
    for case in 0..CASES {
        match overload_compare(&case.to_le_bytes(), |resolution| resolution) {
            Ok(verdict) => solutions += u64::from(verdict.two_pass != fuzz::targets::Resolution::Error),
            Err(disagreement) => panic!("case {case}: {disagreement}"),
        }
    }
    assert!(solutions > CASES / 10, "{solutions} solutions");
    assert!(solutions < CASES, "{solutions} solutions");
}
