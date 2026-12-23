//! `crates/backend/src/link.rs` on the real platform: IR generated, linked by the system `cc` and run through
//! `Processes`, its output and exit code checked; a trap ends the run by a signal; a failing link names `cc` and leaves
//! no executable. On the simulated platform: objects of one name and a path that is not UTF-8 are refused.

use std::path::Path;
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Object, module_generate};
use backend::ir::opcode::{Opcode, TrapKind};
use backend::ir::{Class, FunctionBuilder, SymbolKind, Symbols, Type, Value};
use backend::link::{LINKER, LinkError, executable_link};
use harness::sim::{Faults, Platform, Seed};

use fuzz::generate_ir::{hello_module, string_constant, string_layout};

use crate::{BUILD_DIRECTORY, HELLO_OUTPUT, exit_module, module_run};

#[test]
fn hello_links_and_prints_hello() {
    let output = module_run(hello_module());
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, HELLO_OUTPUT);
}

#[test]
fn strlen_stops_at_the_zero_byte_after_the_count() {
    let mut symbols = Symbols::default();
    let main = symbols.add(SymbolKind::Function, b"zero.main");
    let write = symbols.add(SymbolKind::CFunction, b"write");
    let strlen = symbols.add(SymbolKind::CFunction, b"strlen");
    let text = symbols.add(SymbolKind::Text, b"zero\n");
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let layout = string_layout(&mut builder);
    let literal = string_constant(&mut builder, layout, text, 5);
    let start_place = builder.field(layout, literal, 0);
    let start = builder.load(Type::class(Class::Pointer), start_place);
    let strlen_address = builder.address(strlen);
    let length = builder.call_c(strlen_address, Type::class(Class::U64), &[start]);
    let descriptor = builder.integer(Class::S32, 1);
    let write_address = builder.address(write);
    builder.call_c(write_address, Type::class(Class::S64), &[descriptor, start, length]);
    builder.return_value(None);
    let module =
        backend::ir::Module { name: "zero".to_owned(), symbols, functions: vec![builder.finish()], entry: Some(0) };
    let output = module_run(module);
    assert_eq!(output.code, Some(0));
    assert_eq!(output.stdout, b"zero\n");
}

/// One computed case: `opcode` over two constants of `class`, its result converted to the `s32` exit status.
struct Case {
    opcode: Opcode,
    class: Class,
    left: u128,
    right: u128,
    status: i32,
}

const fn case(opcode: Opcode, class: Class, left: u128, right: u128, status: i32) -> Case {
    Case { opcode, class, left, right, status }
}

const S8_MINUS_ONE: u128 = 0xff;
const S32_MINUS_SEVEN: u128 = 0xffff_fff9;

/// Each result fits an exit status, 0 to 255.
const CASES: &[Case] = &[
    case(Opcode::Add, Class::U8, 200, 50, 250),
    case(Opcode::Sub, Class::S32, 3, 10, 249),
    case(Opcode::Mul, Class::U16, 12, 11, 132),
    case(Opcode::AddWrap, Class::U8, 200, 100, 44),
    case(Opcode::SubWrap, Class::U8, 3, 10, 249),
    case(Opcode::MulWrap, Class::U8, 16, 17, 16),
    case(Opcode::Div, Class::S32, S32_MINUS_SEVEN, 2, 253),
    case(Opcode::Rem, Class::S32, S32_MINUS_SEVEN, 2, 255),
    case(Opcode::Div, Class::U32, 200, 7, 28),
    case(Opcode::Rem, Class::U64, 200, 7, 4),
    case(Opcode::Shl, Class::U8, 3, 4, 48),
    case(Opcode::Shr, Class::S8, 0x80, 4, 248),
    case(Opcode::Shr, Class::U8, 0x80, 4, 8),
    case(Opcode::And, Class::U8, 0b1100, 0b1010, 0b1000),
    case(Opcode::Or, Class::U8, 0b1100, 0b1010, 0b1110),
    case(Opcode::Xor, Class::U8, 0b1100, 0b1010, 0b0110),
    case(Opcode::CompareLt, Class::S8, S8_MINUS_ONE, 1, 1),
    case(Opcode::CompareLt, Class::U8, S8_MINUS_ONE, 1, 0),
    case(Opcode::CompareGe, Class::U128, 1 << 100, 1 << 99, 1),
    case(Opcode::CompareEq, Class::U64, 9, 9, 1),
    case(Opcode::CompareNe, Class::U64, 9, 9, 0),
    case(Opcode::Add, Class::U128, u128::MAX - 1, 1, 255),
    case(Opcode::Mul, Class::S64, u64::MAX as u128, 100, 156),
    case(Opcode::Mul, Class::U128, 300, 3, 132),
    case(Opcode::Mul, Class::S128, u128::MAX - 1, u128::MAX - 2, 6),
    case(Opcode::Div, Class::U128, 1000, 7, 142),
    case(Opcode::Rem, Class::S128, u128::MAX - 6, 2, 255),
];

/// The status a case's program exits with: the result's low byte, a compare's `b1` as 0 or 1.
fn case_module(index: usize, case: &Case) -> backend::ir::Module {
    exit_module(&format!("case{index}"), |builder, _| {
        let left = builder.integer(case.class, case.left);
        let right = builder.integer(case.class, case.right);
        let result = if case.opcode.is_compare() {
            let bit = builder.compare(case.opcode, left, right);
            builder.unary(Opcode::Convert, Type::class(Class::U8), bit)
        } else {
            let right = if case.opcode.is_shift() { builder.integer(Class::U32, case.right) } else { right };
            builder.binary(case.opcode, Type::class(case.class), left, right)
        };
        low_byte_status(builder, result, if case.opcode.is_compare() { Class::U8 } else { case.class })
    })
}

/// `value` as the `s32` exit status: a signed value of 32 bits or fewer converted exactly, its status taken modulo
/// 256 by the system, any other its low byte through `convert_wrap`.
fn low_byte_status(builder: &mut FunctionBuilder, value: Value, class: Class) -> Value {
    if class.bits() > 8 && !(class.is_signed() && class.bits() <= 32) {
        let byte = builder.unary(Opcode::ConvertWrap, Type::class(Class::U8), value);
        return builder.unary(Opcode::Convert, Type::class(Class::S32), byte);
    }
    builder.unary(Opcode::Convert, Type::class(Class::S32), value)
}

#[test]
fn integer_rows_compute_their_table_meaning_on_the_host() {
    for (index, case) in CASES.iter().enumerate() {
        let output = module_run(case_module(index, case));
        assert_eq!(
            output.code,
            Some(case.status),
            "case {index}: {} {} {} {}",
            case.opcode,
            case.class.name(),
            case.left,
            case.right
        );
    }
}

/// A loop over the cases of a switch summed through a slot, block arguments and an element: `0..12` picks 1, 2, 3 or 4
/// for the values 0, 3, 6 and 9 and the default's 10 for the rest, 90 in all.
#[test]
fn blocks_slots_and_switches_run_as_their_rows_say() {
    let output = module_run(exit_module("blocks", |builder, _| {
        let (s32, u64_type) = (Type::class(Class::S32), Type::class(Class::U64));
        let pair = builder.layout_add(8, 4, &[(0, s32), (4, s32)]);
        let (first, copied) = (builder.local(pair), builder.local(pair));
        let zero = builder.integer(Class::S32, 0);
        let index = builder.integer(Class::U64, 1);
        let total = builder.element(s32, first, index);
        builder.store(s32, total, zero);
        let (start, one, trips) =
            (builder.integer(Class::U64, 0), builder.integer(Class::U64, 1), builder.integer(Class::U64, 12));
        let picks: Vec<[Value; 1]> = (1..=4).map(|value| [builder.integer(Class::S32, value)]).collect();
        let ten = [builder.integer(Class::S32, 10)];
        let (header, body, joined, done) = (builder.label(), builder.label(), builder.label(), builder.label());
        builder.jump(header.block(), &[start]);
        builder.label_begin(header, &[u64_type]);
        let count = builder.argument(0);
        let more = builder.compare(Opcode::CompareLt, count, trips);
        builder.branch(more, (body.block(), &[]), (done.block(), &[]));
        builder.label_begin(body, &[]);
        let cases: Vec<(u128, u32, &[Value])> =
            picks.iter().enumerate().map(|(at, pick)| (at as u128 * 3, joined.block(), pick.as_slice())).collect();
        builder.switch(count, (joined.block(), &ten), &cases);
        builder.label_begin(joined, &[s32]);
        let picked = builder.argument(0);
        let sum = builder.load(s32, total);
        let sum = builder.binary(Opcode::Add, s32, sum, picked);
        builder.store(s32, total, sum);
        let next = builder.binary(Opcode::Add, u64_type, count, one);
        builder.jump(header.block(), &[next]);
        builder.label_begin(done, &[]);
        builder.copy(pair, copied, first);
        let read = builder.field(pair, copied, 1);
        builder.load(s32, read)
    }));
    assert_eq!(output.code, Some(90));
}

/// A `check` passes while its condition holds and ends the run when it does not.
#[test]
fn a_check_traps_only_when_false() {
    for (bound, code) in [(4, Some(3)), (3, None)] {
        let output = module_run(exit_module(&format!("check{bound}"), |builder, _| {
            let value = builder.integer(Class::S32, 3);
            let bound = builder.integer(Class::S32, bound);
            let below = builder.compare(Opcode::CompareLt, value, bound);
            builder.check(below, TrapKind::Limit, None);
            value
        }));
        assert_eq!(output.code, code, "3 below {bound}");
    }
}

#[test]
fn overflow_row_gives_wrapped_value_and_flag() {
    let module = exit_module("overflow", |builder, _| {
        let tuple = builder.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))]);
        let (left, right) = (builder.integer(Class::U8, 250), builder.integer(Class::U8, 10));
        let pair = builder.binary(Opcode::AddOverflow, tuple, left, right);
        let value_place = builder.field(tuple, pair, 0);
        let value = builder.load(Type::class(Class::U8), value_place);
        let flag_place = builder.field(tuple, pair, 1);
        let flag = builder.load(Type::class(Class::B1), flag_place);
        let flag = builder.unary(Opcode::Convert, Type::class(Class::U8), flag);
        let hundred = builder.integer(Class::U8, 100);
        let flag_hundreds = builder.binary(Opcode::Mul, Type::class(Class::U8), flag, hundred);
        let sum = builder.binary(Opcode::Add, Type::class(Class::U8), value, flag_hundreds);
        builder.unary(Opcode::Convert, Type::class(Class::S32), sum)
    });
    assert_eq!(module_run(module).code, Some(104));
}

#[test]
fn exact_conversions_keep_values_the_target_holds() {
    let module = exit_module("convert", |builder, _| {
        let value = builder.integer(Class::S64, 77);
        let narrow = builder.unary(Opcode::Convert, Type::class(Class::U8), value);
        let wide = builder.unary(Opcode::Convert, Type::class(Class::U128), narrow);
        let back = builder.unary(Opcode::ConvertWrap, Type::class(Class::U16), wide);
        builder.unary(Opcode::Convert, Type::class(Class::S32), back)
    });
    assert_eq!(module_run(module).code, Some(77));
    let module = exit_module("convert_b8", |builder, _| {
        let value = builder.integer(Class::U16, 1);
        let boolean = builder.unary(Opcode::Convert, Type::class(Class::B8), value);
        builder.unary(Opcode::Convert, Type::class(Class::S32), boolean)
    });
    assert_eq!(module_run(module).code, Some(1));
}

/// A program whose one computation traps: its run ends by a signal, never with a wrong value.
fn trapping(name: &str, body: impl FnOnce(&mut FunctionBuilder) -> Value) {
    let module = exit_module(name, |builder, _| body(builder));
    let output = module_run(module);
    assert_eq!(output.code, None, "`{name}` ends by a signal, not with status {:?}", output.code);
}

#[test]
fn exact_rows_trap_where_the_table_says() {
    trapping("trap_add", |builder| {
        let (left, right) = (builder.integer(Class::U8, 200), builder.integer(Class::U8, 100));
        let sum = builder.binary(Opcode::Add, Type::class(Class::U8), left, right);
        builder.unary(Opcode::Convert, Type::class(Class::S32), sum)
    });
    trapping("trap_divide_zero", |builder| {
        let (left, right) = (builder.integer(Class::S32, 1), builder.integer(Class::S32, 0));
        builder.binary(Opcode::Div, Type::class(Class::S32), left, right)
    });
    trapping("trap_divide_minimum", |builder| {
        let (left, right) =
            (builder.integer(Class::S32, 0x8000_0000), builder.integer(Class::S32, S32_MINUS_SEVEN | 6));
        builder.binary(Opcode::Rem, Type::class(Class::S32), left, right)
    });
    trapping("trap_shift", |builder| {
        let (value, count) = (builder.integer(Class::S32, 1), builder.integer(Class::U8, 32));
        builder.binary(Opcode::Shl, Type::class(Class::S32), value, count)
    });
    trapping("trap_convert_narrow", |builder| {
        let value = builder.integer(Class::U32, 300);
        let narrow = builder.unary(Opcode::Convert, Type::class(Class::U8), value);
        builder.unary(Opcode::Convert, Type::class(Class::S32), narrow)
    });
    trapping("trap_convert_sign", |builder| {
        let value = builder.integer(Class::S32, S32_MINUS_SEVEN);
        let unsigned = builder.unary(Opcode::Convert, Type::class(Class::U64), value);
        builder.unary(Opcode::ConvertWrap, Type::class(Class::S32), unsigned)
    });
    trapping("trap_convert_unsigned_to_signed", |builder| {
        let value = builder.integer(Class::U8, 200);
        let signed = builder.unary(Opcode::Convert, Type::class(Class::S8), value);
        builder.unary(Opcode::Convert, Type::class(Class::S32), signed)
    });
    for (name, class) in [("trap_convert_b8_from_u8", Class::U8), ("trap_convert_b8_from_u16", Class::U16)] {
        trapping(name, |builder| {
            let value = builder.integer(class, 2);
            let boolean = builder.unary(Opcode::Convert, Type::class(Class::B8), value);
            builder.unary(Opcode::Convert, Type::class(Class::S32), boolean)
        });
    }
}

#[test]
fn two_objects_of_one_name_are_refused_before_any_write() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let object = Object { name: "twice".to_owned(), bytes: vec![1, 2, 3], function_count: 1, text: None };
    let objects = [object.clone(), object];
    let result = executable_link(&platform, &objects, Path::new("/out/objects"), Path::new("/out/bin/main"));
    assert_eq!(result, Err(LinkError::DuplicateObject { name: "twice".to_owned() }));
    assert!(!platform.files.exists(Path::new("/out/objects/twice.o")));
}

#[test]
fn a_path_that_is_not_utf8_is_a_write_error_not_a_lossy_argument() {
    use std::os::unix::ffi::OsStrExt;
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let object = Object { name: "main".to_owned(), bytes: vec![1], function_count: 1, text: None };
    let directory = Path::new(std::ffi::OsStr::from_bytes(b"/out/\xffobjects"));
    let result = executable_link(&platform, &[object], directory, Path::new("/out/bin/main"));
    match result {
        Err(LinkError::Write { path, message }) => {
            assert_eq!(path, directory.join("main.o"));
            assert!(message.contains("UTF-8"), "{message}");
        }
        other => panic!("a non-UTF-8 object path gave {other:?}"),
    }
}

#[test]
fn failed_link_names_cc_and_removes_the_output() {
    let module = exit_module("undefined", |builder, symbols| {
        let missing = symbols.add(SymbolKind::CFunction, b"nya_link_test_undefined_symbol");
        let missing_address = builder.address(missing);
        builder.call_c(missing_address, Type::class(Class::S32), &[])
    });
    let object = module_generate(&Arc::new(module), &CodegenOptions::host()).expect("the module generates");
    let platform = Platform::real();
    let directory = Path::new(BUILD_DIRECTORY).join("undefined");
    let executable = directory.join("undefined");
    let result = executable_link(&platform, &[object], &directory.join("objects"), &executable);
    match &result {
        Err(LinkError::Failed { tool, code: Some(_), stderr }) => {
            assert_eq!(tool, LINKER);
            assert!(stderr.contains("nya_link_test_undefined_symbol"), "{stderr}");
        }
        other => panic!("a link of an undefined symbol gave {other:?}"),
    }
    let error = result.expect_err("the link fails");
    assert_eq!(error.tool(), Some(LINKER));
    assert!(error.to_string().contains("`cc`"), "{error}");
    assert!(!platform.files.exists(&executable), "a failed link left {}", executable.display());
}

/// `nya build -mode release` of `source` as `BUILD_DIRECTORY/<case>/main.nl` through `cli::run`; the executable.
fn release_built(platform: &Platform, case: &str, source: &[u8]) -> Vec<u8> {
    let directory = Path::new(BUILD_DIRECTORY).join(case);
    let path = directory.join("main.nl");
    platform.files.write(&path, source).expect("the source writes");
    let executable = directory.join("out/bin/main");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let path_word = path.to_str().expect("the case path is UTF-8").to_owned();
    let arguments = ["build".to_owned(), path_word, "-mode".to_owned(), "release".to_owned()];
    assert_eq!(cli::run(&arguments, platform), 0, "nya build -mode release of {case}");
    platform.files.read(&executable).expect("the executable is written")
}

#[test]
fn r197_a_dead_branch_and_an_unreached_function_cost_nothing_in_the_executable() {
    let with_dead_code = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    io.print_line(\"live\");
    if build.target.os == .windows {
        console_attach();
    }
};

const console_attach := fn() {
    io.print_line(\"attached a windows console\");
};

const subsystem_unused := fn() {
    io.print_line(\"a subsystem nothing calls\");
};
";
    let without = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    io.print_line(\"live\");
    // The other build's dead branch
    // stood on these
    // three lines.
};
";
    let platform = Platform::real();
    let dead = release_built(&platform, "r197_dead_code", with_dead_code);
    let live = release_built(&platform, "r197_dead_code", without);
    assert_eq!(dead.len(), live.len(), "the dead branch and the unreached functions add no byte");
    for (marker, what) in [
        (&b"a subsystem nothing calls"[..], "the unreached function's literal is dropped"),
        (&b"attached a windows console"[..], "the dead branch's callee and its literal are dropped"),
    ] {
        assert!(!dead.windows(marker.len()).any(|window| window == marker), "{what}");
    }
}
