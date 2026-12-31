//! `crates/backend/src/link.rs` on the real platform: IR generated, linked by the system `cc` and run through
//! `Processes`, its output and exit code checked; a trap ends the run with status 101; a failing link names `cc`,
//! leaves the last build's executable and tells objects the linker refuses from an `ld` that cannot write. On the
//! simulated platform: objects of one name and a path that is not UTF-8 are refused, and a link that fails at any step,
//! beside another one too, leaves the executable and its notices as they were.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{CodegenOptions, Object, Target, module_generate};
use backend::ir::opcode::{Opcode, TrapKind};
use backend::ir::{Class, FunctionBuilder, Module, SymbolIndex, SymbolKind, Symbols, Type, Value};
use backend::link::{LINKER, Libraries, LinkError, executable_link, libraries_read, libraries_shipped};
use harness::log::Level;
use harness::sim::{
    DirectoryEntry, EntryKind, FaultKind, Faults, FileLock, FileSystem, Platform, ProcessCommand, ProcessOutput,
    Processes, Seed,
};

use harness::trace::{SessionOptions, session_begin};

use fuzz::generate_ir::{hello_module, string_constant, string_layout};

use crate::{
    BUILD_DIRECTORY, HELLO_OUTPUT, arguments, executable_build, executable_run, exit_module, llc_run, module_run,
};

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
    let module = Module { name: "zero".to_owned(), symbols, functions: vec![builder.finish()], entry: Some(0) };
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
    case(Opcode::Subtract, Class::S32, 3, 10, 249),
    case(Opcode::Multiply, Class::U16, 12, 11, 132),
    case(Opcode::AddWrap, Class::U8, 200, 100, 44),
    case(Opcode::SubtractWrap, Class::U8, 3, 10, 249),
    case(Opcode::MultiplyWrap, Class::U8, 16, 17, 16),
    case(Opcode::Divide, Class::S32, S32_MINUS_SEVEN, 2, 253),
    case(Opcode::Remainder, Class::S32, S32_MINUS_SEVEN, 2, 255),
    case(Opcode::Divide, Class::U32, 200, 7, 28),
    case(Opcode::Remainder, Class::U64, 200, 7, 4),
    case(Opcode::DivideWrap, Class::S8, 0x80, S8_MINUS_ONE, 128),
    case(Opcode::RemainderWrap, Class::U8, 200, 0, 0),
    case(Opcode::ShiftLeft, Class::U8, 3, 4, 48),
    case(Opcode::ShiftRight, Class::S8, 0x80, 4, 248),
    case(Opcode::ShiftRight, Class::U8, 0x80, 4, 8),
    case(Opcode::BitAnd, Class::U8, 0b1100, 0b1010, 0b1000),
    case(Opcode::BitOr, Class::U8, 0b1100, 0b1010, 0b1110),
    case(Opcode::BitXor, Class::U8, 0b1100, 0b1010, 0b0110),
    case(Opcode::CompareLess, Class::S8, S8_MINUS_ONE, 1, 1),
    case(Opcode::CompareLess, Class::U8, S8_MINUS_ONE, 1, 0),
    case(Opcode::CompareGreaterEqual, Class::U128, 1 << 100, 1 << 99, 1),
    case(Opcode::Equal, Class::U64, 9, 9, 1),
    case(Opcode::NotEqual, Class::U64, 9, 9, 0),
    case(Opcode::Add, Class::U128, u128::MAX - 1, 1, 255),
    case(Opcode::Multiply, Class::S64, u64::MAX as u128, 100, 156),
    case(Opcode::Multiply, Class::U128, 300, 3, 132),
    case(Opcode::Multiply, Class::S128, u128::MAX - 1, u128::MAX - 2, 6),
    case(Opcode::Divide, Class::U128, 1000, 7, 142),
    case(Opcode::Remainder, Class::S128, u128::MAX - 6, 2, 255),
];

/// The status a case's program exits with: the result's low byte, a compare's `b1` as 0 or 1.
fn case_module(index: usize, case: &Case) -> Module {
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
        let more = builder.compare(Opcode::CompareLess, count, trips);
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
    for (bound, code) in [(4, Some(3)), (3, TRAP_STATUS)] {
        let output = module_run(exit_module(&format!("check{bound}"), |builder, _| {
            let value = builder.integer(Class::S32, 3);
            let bound = builder.integer(Class::S32, bound);
            let below = builder.compare(Opcode::CompareLess, value, bound);
            builder.check(below, TrapKind::Limit, None);
            value
        }));
        assert_eq!(output.code, code, "3 below {bound}");
    }
}

/// Runs on this machine the IR `module` lowers to for `aarch64`, its two target lines removed and `llc` compiling it,
/// so the rows that architecture computes at `i32` are checked by their results wherever the tests run. Its trap
/// is an instruction of that architecture in assembly, which this machine's own replaces.
fn aarch64_ir_run(module: Module) -> ProcessOutput {
    let platform = Platform::real();
    let name = format!("aarch64_{}", module.name);
    let mut options = CodegenOptions { text: true, ..CodegenOptions::host() };
    options.target.triple = "aarch64-unknown-linux-gnu".to_owned();
    let object = module_generate(&Arc::new(module), &options).expect("the module generates");
    let text = object.text.as_deref().expect("text was asked");
    assert!(!text.contains(".with.overflow.i8") && !text.contains(".with.overflow.i16"), "{text}");
    // The illegal instruction a trap is there, written for this machine.
    let lines: Vec<String> =
        text.lines().filter(|line| !line.starts_with("target ")).map(|line| line.replace("udf #0", "ud2")).collect();
    let directory = Path::new(BUILD_DIRECTORY).join(&name);
    let (ir_path, object_path) = (directory.join("module.ll"), directory.join("module.o"));
    platform.files.write(&ir_path, lines.join("\n").as_bytes()).expect("the IR writes");
    let paths = [&object_path, &ir_path].map(|path| path.to_string_lossy());
    let words = arguments(&["-O0", "-relocation-model=pic", "-filetype=obj", "-o", &paths[0], &paths[1]]);
    llc_run(&platform, words);
    let bytes = platform.files.read(&object_path).expect("llc wrote the object");
    let executable = executable_build(&platform, &name, &[Object { bytes, ..object }]);
    executable_run(&executable, None)
}

#[test]
fn rows_aarch64_widens_compute_the_same_and_trap_the_same() {
    const EXACT: &[Case] = &[
        case(Opcode::Add, Class::S8, S8_MINUS_ONE, 0x80 - 1, 126),
        case(Opcode::Subtract, Class::S16, 0xffff, 0x7fff, 0),
        case(Opcode::Multiply, Class::S8, 0xf0, 8, 128),
        case(Opcode::Multiply, Class::U16, 0xff, 0x101, 255),
        case(Opcode::Divide, Class::S8, 0x80, 2, 192),
        case(Opcode::Remainder, Class::S16, 0xfff9, 2, 255),
        case(Opcode::Divide, Class::U8, 0xff, 2, 127),
    ];
    let narrow = CASES.iter().filter(|case| case.class.bits() < 32);
    for (index, case) in narrow.chain(EXACT).enumerate() {
        let what = format!("{} {} {} {}", case.opcode, case.class.name(), case.left, case.right);
        assert_eq!(aarch64_ir_run(case_module(index, case)).code, Some(case.status), "{what}");
        assert_eq!(module_run(case_module(1000 + index, case)).code, Some(case.status), "{what} on the host");
    }
    const TRAPPING: &[Case] = &[
        case(Opcode::Add, Class::U8, 200, 56, 0),
        case(Opcode::Add, Class::S8, 0x7f, 1, 0),
        case(Opcode::Subtract, Class::U16, 0, 1, 0),
        case(Opcode::Subtract, Class::S8, 0x80, 1, 0),
        case(Opcode::Multiply, Class::U16, 0xffff, 0xffff, 0),
        case(Opcode::Multiply, Class::S16, 0x8000, 0x8000, 0),
        case(Opcode::Divide, Class::S8, 0x80, S8_MINUS_ONE, 0),
        case(Opcode::Remainder, Class::S16, 0x8000, 0xffff, 0),
        case(Opcode::Divide, Class::U8, 1, 0, 0),
    ];
    for (index, case) in TRAPPING.iter().enumerate() {
        let what = format!("{} {} {} {}", case.opcode, case.class.name(), case.left, case.right);
        assert_eq!(aarch64_ir_run(case_module(2000 + index, case)).code, TRAP_STATUS, "{what} traps");
        assert_eq!(module_run(case_module(3000 + index, case)).code, TRAP_STATUS, "{what} traps on the host");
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
        let flag_hundreds = builder.binary(Opcode::Multiply, Type::class(Class::U8), flag, hundred);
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

#[test]
fn narrow_values_cross_nya_calls_at_i32_and_keep_their_bits() {
    let mut module = exit_module("narrow_calls", |builder, symbols| {
        let mix = symbols.add(SymbolKind::Function, b"narrow_calls.mix");
        let double = symbols.add(SymbolKind::Function, b"narrow_calls.double");
        let tuple = builder.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))]);
        let narrow = [
            builder.integer(Class::S8, S8_MINUS_ONE),
            builder.integer(Class::U8, 200),
            builder.integer(Class::S16, 0xfed4),
            builder.integer(Class::U16, 0xffff),
        ];
        let mixed = builder.call(mix, Type::class(Class::S16), &narrow);
        let pair = builder.call(double, tuple, &[narrow[1]]);
        let value_place = builder.field(tuple, pair, 0);
        let value = builder.load(Type::class(Class::U8), value_place);
        let flag_place = builder.field(tuple, pair, 1);
        let flag = builder.load(Type::class(Class::B1), flag_place);
        let s32_type = Type::class(Class::S32);
        let terms = [mixed, value, flag].map(|term| builder.unary(Opcode::Convert, s32_type, term));
        let sum = builder.binary(Opcode::Add, s32_type, terms[0], terms[1]);
        builder.binary(Opcode::Add, s32_type, sum, terms[2])
    });
    let symbol = |module: &Module, name: &[u8]| {
        let entries = &module.symbols.entries;
        let position = entries.iter().position(|entry| module.symbols.symbol_bytes(*entry) == name).expect("named");
        SymbolIndex(position as u32)
    };
    let s32_type = Type::class(Class::S32);
    let parameters = [Class::S8, Class::U8, Class::S16, Class::U16].map(Type::class);
    let mut mix = FunctionBuilder::new(symbol(&module, b"narrow_calls.mix"), &parameters, Type::class(Class::S16));
    let mut sum = mix.integer(Class::S32, 0xffff_0000);
    for index in 0..4 {
        let argument = mix.parameter(index);
        let term = mix.unary(Opcode::Convert, s32_type, argument);
        sum = mix.binary(Opcode::Add, s32_type, sum, term);
    }
    let returned = mix.unary(Opcode::Convert, Type::class(Class::S16), sum);
    mix.return_value(Some(returned));
    let mut double =
        FunctionBuilder::new(symbol(&module, b"narrow_calls.double"), &[Type::class(Class::U8)], Type::layout(0));
    let tuple = double.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))]);
    let argument = double.parameter(0);
    let doubled = double.binary(Opcode::AddOverflow, tuple, argument, argument);
    double.return_value(Some(doubled));
    module.functions.extend([mix.finish(), double.finish()]);
    let options = CodegenOptions { text: true, ..CodegenOptions::host() };
    let object = module_generate(&Arc::new(module.clone()), &options).expect("the module generates");
    let text = object.text.expect("text was asked");
    let prototype = "define i32 @narrow_calls.mix(ptr %0, i32 %1, i32 %2, i32 %3, i32 %4)";
    assert!(text.contains(prototype), "{text}");
    // -65536 - 1 + 200 - 300 + 65535 is -102, and 200 doubled wraps to 144 and overflows.
    assert_eq!(module_run(module).code, Some(-102 + 144 + 1));
}

/// Has C write `byte` over the flag of a checked `u8` sum's tuple and gives the tuple's value.
fn flag_written_by_c(builder: &mut FunctionBuilder, symbols: &mut Symbols, tuple: Type, byte: u128) -> Value {
    let memset = symbols.add(SymbolKind::CFunction, b"memset");
    let one = builder.integer(Class::U8, 1);
    let pair = builder.binary(Opcode::AddOverflow, tuple, one, one);
    let flag_place = builder.field(tuple, pair, 1);
    let address = builder.address(memset);
    let written = [builder.integer(Class::S32, byte), builder.integer(Class::U64, 1)];
    builder.call_c(address, Type::class(Class::Pointer), &[flag_place, written[0], written[1]]);
    pair
}

/// C may leave any byte where a `b1` is read: a load takes its low bit, from the function's own tuple and from one a
/// nya call returned, copied field by field; neither reads the byte as an `i1`, whose value LLVM leaves unspecified for
/// any byte but 0 and 1, so what one machine's code happens to give proves nothing alone.
#[test]
fn a_b1_loaded_from_a_byte_c_wrote_is_its_low_bit() {
    let tuple_layout = |builder: &mut FunctionBuilder| {
        builder.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))])
    };
    for (byte, bit) in [(0, 0), (1, 1), (2, 0), (3, 1), (0xfe, 0), (0xff, 1)] {
        let name = format!("c_byte_{byte}");
        let callee = format!("{name}.flagged");
        let mut module = exit_module(&name, |builder, symbols| {
            let flagged = symbols.add(SymbolKind::Function, callee.as_bytes());
            let tuple = tuple_layout(builder);
            let own = flag_written_by_c(builder, symbols, tuple, byte);
            let returned = builder.call(flagged, tuple, &[]);
            let s32_type = Type::class(Class::S32);
            let [own, returned] = [own, returned].map(|pair| {
                let flag_place = builder.field(tuple, pair, 1);
                let flag = builder.load(Type::class(Class::B1), flag_place);
                builder.unary(Opcode::Convert, s32_type, flag)
            });
            let ten = builder.integer(Class::S32, 10);
            let tens = builder.binary(Opcode::MultiplyWrap, s32_type, returned, ten);
            builder.binary(Opcode::AddWrap, s32_type, own, tens)
        });
        let flagged = module.symbols.add(SymbolKind::Function, callee.as_bytes());
        let mut builder = FunctionBuilder::new(flagged, &[], Type::layout(0));
        let tuple = tuple_layout(&mut builder);
        let pair = flag_written_by_c(&mut builder, &mut module.symbols, tuple, byte);
        builder.return_value(Some(pair));
        module.functions.push(builder.finish());
        let options = CodegenOptions { text: true, ..CodegenOptions::host() };
        let object = module_generate(&Arc::new(module.clone()), &options).expect("the module generates");
        let text = object.text.expect("text was asked");
        assert!(!text.contains("load i1"), "{text}");
        assert_eq!(module_run(module).code, Some(11 * bit), "the byte {byte}");
    }
}

/// The status every trap ends the process with, R-121.
const TRAP_STATUS: Option<i32> = Some(101);

/// A program whose one computation traps: its run ends with status 101, never with a wrong value.
fn trapping(name: &str, body: impl FnOnce(&mut FunctionBuilder) -> Value) {
    let module = exit_module(name, |builder, _| body(builder));
    let output = module_run(module);
    assert_eq!(output.code, TRAP_STATUS, "`{name}` traps");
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
        builder.binary(Opcode::Divide, Type::class(Class::S32), left, right)
    });
    trapping("trap_divide_minimum", |builder| {
        let (left, right) =
            (builder.integer(Class::S32, 0x8000_0000), builder.integer(Class::S32, S32_MINUS_SEVEN | 6));
        builder.binary(Opcode::Remainder, Type::class(Class::S32), left, right)
    });
    trapping("trap_shift", |builder| {
        let (value, count) = (builder.integer(Class::S32, 1), builder.integer(Class::U8, 32));
        builder.binary(Opcode::ShiftLeft, Type::class(Class::S32), value, count)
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
    let object = Object { name: "twice".to_owned(), bytes: vec![1, 2, 3], function_count: 1, text: None, passes: None };
    let objects = [object.clone(), object];
    let result = executable_link(
        &platform,
        &objects,
        &Libraries::default(),
        Path::new("/out/objects"),
        Path::new("/out/bin/main"),
    );
    assert_eq!(result, Err(LinkError::DuplicateObject { name: "twice".to_owned() }));
    assert!(!platform.files.exists(Path::new("/out/objects/twice.o")));
}

#[test]
fn a_path_that_is_not_utf8_is_a_write_error_not_a_lossy_argument() {
    use std::os::unix::ffi::OsStrExt;
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let object = Object { name: "main".to_owned(), bytes: vec![1], function_count: 1, text: None, passes: None };
    let directory = Path::new(std::ffi::OsStr::from_bytes(b"/out/\xffobjects"));
    let result = executable_link(&platform, &[object], &Libraries::default(), directory, Path::new("/out/bin/main"));
    match result {
        Err(LinkError::Write { path, message }) => {
            assert_eq!(path, directory.join("main.o"));
            assert!(message.contains("UTF-8"), "{message}");
        }
        other => panic!("a non-UTF-8 object path gave {other:?}"),
    }
}

#[test]
fn a_link_that_fails_before_the_linker_runs_keeps_the_last_executable() {
    use std::os::unix::ffi::OsStrExt;
    let object =
        |name: &str| Object { name: name.to_owned(), bytes: vec![1], function_count: 1, text: None, passes: None };
    let output = Path::new("/out/bin/main");
    let blocked = Path::new("/out/blocked");
    let not_utf8 = Path::new(std::ffi::OsStr::from_bytes(b"/out/\xffobjects"));
    let cases = [
        (vec![object("twice"), object("twice")], Path::new("/out/objects"), "two objects of one name"),
        (vec![object("main")], not_utf8, "a path that is not UTF-8"),
        (vec![object("main")], blocked, "an object that cannot be written"),
    ];
    for (objects, directory, case) in cases {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        platform.files.write(blocked, b"a file where the directory would be").expect("the file writes");
        platform.files.write(output, b"the last build").expect("the old executable writes");
        let error = executable_link(&platform, &objects, &Libraries::default(), directory, output).expect_err(case);
        assert_eq!(error.tool(), None, "{case} fails before the linker: {error}");
        let kept = platform.files.read(output).expect("the last build's executable stands");
        assert_eq!(kept, b"the last build", "{case} changed the last build's executable: {error}");
    }
}

/// A linker that runs while another build links the same program from other objects, as when two commands build one
/// project: it reads its own objects after that and exits with `code`.
struct OvertakenLinker {
    platform: Platform,
    code: i32,
    read: Mutex<Vec<u8>>,
}

impl Processes for OvertakenLinker {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let linker =
            Arc::new(RecordingLinker { files: self.platform.files.clone(), arguments: Mutex::default(), code: 0 });
        let platform = Platform { processes: linker, ..self.platform.clone() };
        let output = Path::new("/out/bin/main");
        executable_link(&platform, &[main_object(b"other")], &Libraries::default(), Path::new("/out/objects"), output)
            .expect("the other build links");
        let object = command.arguments.iter().find(|argument| argument.ends_with(".o")).expect("an object");
        *self.read.lock().unwrap_or_else(PoisonError::into_inner) = self.platform.files.read(Path::new(object))?;
        let linked = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1).expect("an output");
        self.platform.files.write(Path::new(linked), b"overtaken")?;
        Ok(ProcessOutput { code: Some(self.code), stdout: Vec::new(), stderr: Vec::new() })
    }
}

fn main_object(bytes: &[u8]) -> Object {
    Object { name: "main".to_owned(), bytes: bytes.to_vec(), function_count: 1, text: None, passes: None }
}

/// The result of a link that another build overtakes, the object its linker read and the executable that is left.
fn overtaken_link(code: i32) -> (Result<(), LinkError>, Vec<u8>, Vec<u8>) {
    let simulated = Platform::simulated(Seed(0), Faults::NONE);
    let linker = Arc::new(OvertakenLinker { platform: simulated.clone(), code, read: Mutex::default() });
    let platform = Platform { processes: linker.clone(), ..simulated };
    let output = Path::new("/out/bin/main");
    let objects = [main_object(b"own")];
    let result = executable_link(&platform, &objects, &Libraries::default(), Path::new("/out/objects"), output);
    let read = linker.read.lock().unwrap_or_else(PoisonError::into_inner).clone();
    (result, read, platform.files.read(output).expect("an executable stands"))
}

#[test]
fn a_link_reads_its_own_objects_after_another_build_wrote_the_same_modules() {
    let (result, read, executable) = overtaken_link(0);
    assert_eq!(result, Ok(()));
    assert_eq!(String::from_utf8_lossy(&read), "own");
    assert_eq!(executable, b"overtaken");
}

#[test]
fn a_failed_link_leaves_the_executable_another_build_made_meanwhile() {
    let (result, _, executable) = overtaken_link(1);
    assert!(matches!(result, Err(LinkError::Failed { .. })), "{result:?}");
    assert_eq!(executable, b"linked");
}

/// Faults of half of all renames, which may report an error after they took effect.
const RENAME_FAULTS: Faults = Faults::NONE.with(FaultKind::RenameError, 500);

/// The executable and the notices beside it are of one link, whatever its last rename reports.
#[test]
fn an_executable_whose_rename_fails_keeps_its_own_notices() {
    let output = Path::new("/out/bin/main");
    let (mut kept, mut replaced) = (0, 0);
    for seed in 0..400 {
        let simulated = archives_write(Platform::simulated(Seed(seed), RENAME_FAULTS));
        let last = libraries_link(&simulated, &["zip"], 0).2;
        simulated.files.write(output, b"the last build").expect("the last executable writes");
        let linked: &[&str] = if seed % 2 == 0 { &["font"] } else { &["c"] };
        let options = SessionOptions { clock: simulated.clock.clone(), fault_probe: None, log_level: Level::Error };
        let session = session_begin(options);
        let (_, _, notices) = libraries_link(&simulated, linked, 0);
        session.end();
        let fired = simulated.faults.fired();
        if !fired.iter().any(|fault| fault.at == output) || fired.iter().any(|fault| fault.at != output) {
            continue;
        }
        if simulated.files.read(output).expect("an executable stands") == b"the last build" {
            assert_eq!(notices, last, "seed {seed}: the last executable lost its notices");
            kept += 1;
        } else {
            assert_ne!(notices, last, "seed {seed}: the new executable has the last one's notices");
            replaced += 1;
        }
    }
    assert!(kept > 0, "no rename failed");
    assert!(replaced > 0, "no rename that reported an error took effect");
}

/// A linker whose executable is the text it is given.
struct TextLinker {
    files: Arc<dyn FileSystem>,
    text: &'static str,
}

impl Processes for TextLinker {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1).expect("an output");
        self.files.write(Path::new(output), self.text.as_bytes())?;
        Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() })
    }
}

/// Links the shipped library `library` into an executable whose text is the library's name.
fn library_link(platform: &Platform, library: &'static str) -> Result<(), LinkError> {
    let linker = Arc::new(TextLinker { files: platform.files.clone(), text: library });
    let platform = Platform { processes: linker, ..platform.clone() };
    let libraries = libraries_read(&platform, archives_target(), Path::new(ARCHIVES), &names(&[library]))?;
    executable_link(&platform, &[main_object(b"1")], &libraries, Path::new("/out/objects"), Path::new("/out/bin/main"))
}

/// The files of a build beside which another one links `library` whole, right before the call number `at`, the moment
/// after a rename counted as one more. One that comes while the first holds the lock waits for it.
struct OvertakenFiles {
    platform: Platform,
    library: &'static str,
    at: usize,
    calls: AtomicUsize,
    is_locked: AtomicBool,
    is_waiting: AtomicBool,
}

impl OvertakenFiles {
    fn call_count(&self) {
        if self.calls.fetch_add(1, Ordering::Relaxed) != self.at {
            return;
        }
        if self.is_locked.load(Ordering::Relaxed) {
            self.is_waiting.store(true, Ordering::Relaxed);
        } else {
            self.other_link();
        }
    }

    fn other_link(&self) {
        library_link(&self.platform, self.library).expect("the other build links");
    }
}

/// The lock of `OvertakenFiles`, which lets a waiting build in once it is dropped.
struct OvertakenLock<'files> {
    files: &'files OvertakenFiles,
}

impl FileLock for OvertakenLock<'_> {}

impl Drop for OvertakenLock<'_> {
    fn drop(&mut self) {
        self.files.is_locked.store(false, Ordering::Relaxed);
        if self.files.is_waiting.swap(false, Ordering::Relaxed) {
            self.files.other_link();
        }
    }
}

impl FileSystem for OvertakenFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        self.call_count();
        self.platform.files.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.call_count();
        self.platform.files.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.call_count();
        self.platform.files.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.call_count();
        self.platform.files.entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.call_count();
        self.platform.files.exists(path)
    }

    fn lock(&self, _path: &Path) -> io::Result<Box<dyn FileLock + '_>> {
        self.call_count();
        self.is_locked.store(true, Ordering::Relaxed);
        Ok(Box::new(OvertakenLock { files: self }))
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.call_count();
        self.platform.files.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.call_count();
        self.platform.files.rename(from, to)?;
        self.call_count();
        Ok(())
    }
}

/// Another build that comes at any call of this one's fails neither, and an executable that links a library has its
/// notices whichever of the two came last, R-404.
#[test]
fn an_overtaken_build_links_and_leaves_the_notices_of_the_other() {
    const ZIP_NOTICES: &[u8] = b"zip's licence\n";
    // It links zip.
    const FONT_NOTICES: &[u8] = b"font's licence\n\nzip's licence\n";
    let builds =
        [("font", "c", "c"), ("font", "zip", "c"), ("font", "c", "zip"), ("c", "c", "zip"), ("c", "font", "zip")];
    for (last, own, other) in builds {
        let mut at = 0;
        loop {
            let platform = archives_simulated();
            library_link(&platform, last).expect("the last build links");
            let files = Arc::new(OvertakenFiles {
                platform: platform.clone(),
                library: other,
                at,
                calls: AtomicUsize::new(0),
                is_locked: AtomicBool::new(false),
                is_waiting: AtomicBool::new(false),
            });
            let case = format!("{own} after {last}, {other} before call {at}");
            assert_eq!(library_link(&Platform { files: files.clone(), ..platform.clone() }, own), Ok(()), "{case}");
            if files.calls.load(Ordering::Relaxed) <= at {
                break;
            }
            let executable = platform.files.read(Path::new("/out/bin/main")).expect("an executable stands");
            let notices = platform.files.read(Path::new("/out/bin/main.licenses.txt")).ok();
            let is_font = executable == b"font";
            if executable != b"c" {
                assert_eq!(notices.as_deref(), Some(if is_font { FONT_NOTICES } else { ZIP_NOTICES }), "{case}");
            }
            at += 1;
        }
        assert!(at > 4, "the other build comes at {at} calls alone");
    }
}

/// The object of a module `name` that calls C's `symbol` for its exit code.
fn calling_object(name: &str, symbol: &[u8]) -> Object {
    let module = exit_module(name, |builder, symbols| {
        let callee = symbols.add(SymbolKind::CFunction, symbol);
        let address = builder.address(callee);
        builder.call_c(address, Type::class(Class::S32), &[])
    });
    module_generate(&Arc::new(module), &CodegenOptions::host()).expect("the module generates")
}

/// Whatever the linker refuses the objects over is a refusal: a symbol nothing defines, and one that is no function,
/// libc's thread-local `errno`.
#[test]
fn refused_objects_name_cc_and_the_symbol_and_keep_the_last_executable() {
    let platform = Platform::real();
    for (name, symbol) in [
        ("undefined", "nya_link_test_undefined_symbol"),
        ("thread_local", "errno"),
        ("words_of_a_kill", "terminated with signal"),
    ] {
        let object = calling_object(name, symbol.as_bytes());
        let directory = Path::new(BUILD_DIRECTORY).join(name);
        let executable = directory.join(name);
        platform.files.write(&executable, b"the last build").expect("the last executable writes");
        let result =
            executable_link(&platform, &[object], &Libraries::default(), &directory.join("objects"), &executable);
        match &result {
            Err(LinkError::Refused { tool, stderr }) => {
                assert_eq!(tool, LINKER);
                assert!(stderr.contains(symbol), "{stderr}");
                assert!(stderr.contains(&format!("objects/{name}.o")), "the object by the name of its place: {stderr}");
            }
            other => panic!("a link of `{symbol}` gave {other:?}"),
        }
        let error = result.expect_err("the link fails");
        assert_eq!(error.tool(), Some(LINKER));
        assert!(error.to_string().contains("`cc`"), "{error}");
        let mut left = platform.files.read_dir(&directory.join("objects")).expect("the objects' directory reads");
        left.retain(|path| path.extension().is_some_and(|extension| extension == "link"));
        assert!(left.is_empty(), "a failed link left {left:?}");
        let kept = platform.files.read(&executable).expect("the last executable stands");
        assert_eq!(kept, b"the last build", "a failed link changed {}", executable.display());
    }
}

/// `cc` exits 1 when its `ld` cannot write, as it does for objects it refuses, and that is no refusal: neither when
/// nothing fits, nor when only an executable without the program's bytes would, nor when the write ends `ld` by a signal.
#[test]
fn a_linker_that_cannot_write_refuses_no_object() {
    const LITERAL_BYTES: usize = 1 << 20;
    let small = exit_module("unwritable", |builder, _| builder.integer(Class::S32, 0));
    let padded = exit_module("unwritable_large", |builder, symbols| {
        let text = symbols.add(SymbolKind::Text, &vec![b'x'; LITERAL_BYTES]);
        let strlen = symbols.add(SymbolKind::CFunction, b"strlen");
        let start = builder.address(text);
        let address = builder.address(strlen);
        let length = builder.call_c(address, Type::class(Class::U64), &[start]);
        builder.unary(Opcode::ConvertWrap, Type::class(Class::S32), length)
    });
    let platform = crate::process::platform_limited();
    let killed = Module { name: "killed".to_owned(), ..small.clone() };
    for (module, blocks, signal) in
        [(small, 1, "trap '' XFSZ"), (padded, LITERAL_BYTES / 1024 / 2, "trap '' XFSZ"), (killed, 1, "trap - XFSZ")]
    {
        let name = module.name.clone();
        let object = module_generate(&Arc::new(module), &CodegenOptions::host()).expect("the module generates");
        let processes = Arc::new(FileSizeLimited { processes: platform.processes.clone(), blocks, signal });
        let limited = Platform { processes, ..platform.clone() };
        let directory = Path::new(BUILD_DIRECTORY).join(&name);
        let result = executable_link(
            &limited,
            &[object],
            &Libraries::default(),
            &directory.join("objects"),
            &directory.join(&name),
        );
        match result {
            Err(LinkError::Failed { tool, code: Some(1), stderr }) => {
                assert_eq!(tool, LINKER);
                assert!(!stderr.is_empty(), "`cc` says what failed");
            }
            other => panic!("`{name}`: a link whose `ld` cannot write its output gave {other:?}"),
        }
    }
}

/// Runs each program under a shell's limit of `blocks`, each 1024 bytes, on the files it writes, so `cc` starts and its
/// `ld` meets a failed write, as on a full disk, or the limit's signal, as `signal` traps it.
struct FileSizeLimited {
    processes: Arc<dyn Processes>,
    blocks: usize,
    signal: &'static str,
}

impl Processes for FileSizeLimited {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let script = format!("{}; ulimit -f {}; exec \"$0\" \"$@\"", self.signal, self.blocks);
        let program = command.program.display().to_string();
        let arguments = ["-c".to_owned(), script, program].into_iter().chain(command.arguments.iter().cloned());
        self.processes.run(&ProcessCommand {
            program: "bash".into(),
            arguments: arguments.collect(),
            directory: command.directory.clone(),
            environment: command.environment.clone(),
        })
    }
}

/// Where the shipped archives of the simulated platform lie, one directory for each library of the target.
const ARCHIVES: &str = "/toolchain/archives";

fn archives_target() -> &'static Target {
    Target::find("x86_64-linux").expect("the target table has the row")
}

/// Three shipped libraries: `font` takes `zip` and libm, `image` takes `zip` too, and `zip` takes libc's threads.
fn archives_simulated() -> Platform {
    archives_write(Platform::simulated(Seed(0), Faults::NONE))
}

fn archives_write(platform: Platform) -> Platform {
    for (name, link) in [
        ("font", "archive zip\nsystem m\n"),
        ("image", "archive zip\nsystem m\nsystem dl\n"),
        ("zip", "system pthread\n"),
    ] {
        let directory = Path::new(ARCHIVES).join(archives_target().archives_directory).join(name);
        for (file, text) in [
            ("link", link.to_owned()),
            ("licences.txt", format!("{name}'s licence\n")),
            (&format!("lib{name}.a"), String::new()),
        ] {
            platform.files.write(&directory.join(file), text.as_bytes()).expect("the simulated file system writes");
        }
    }
    platform
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// A linker that keeps its arguments and writes the executable, or fails.
struct RecordingLinker {
    files: Arc<dyn FileSystem>,
    arguments: Mutex<Vec<String>>,
    code: i32,
}

impl Processes for RecordingLinker {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1).expect("an output");
        self.files.write(Path::new(output), b"linked")?;
        *self.arguments.lock().unwrap_or_else(PoisonError::into_inner) = command.arguments.clone();
        Ok(ProcessOutput { code: Some(self.code), stdout: Vec::new(), stderr: Vec::new() })
    }
}

/// Links one object with the libraries `linked` names: the result, the linker's arguments, and the notices beside it.
fn libraries_link(
    platform: &Platform,
    linked: &[&str],
    code: i32,
) -> (Result<(), LinkError>, Vec<String>, Option<String>) {
    let linker = Arc::new(RecordingLinker { files: platform.files.clone(), arguments: Mutex::default(), code });
    let platform = Platform { processes: linker.clone(), ..platform.clone() };
    let libraries =
        libraries_read(&platform, archives_target(), Path::new(ARCHIVES), &names(linked)).expect("the libraries read");
    let object = Object { name: "main".to_owned(), bytes: vec![1], function_count: 1, text: None, passes: None };
    let output = Path::new("/out/bin/main");
    let result = executable_link(&platform, &[object], &libraries, Path::new("/out/objects"), output);
    let arguments = linker.arguments.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let notices = platform.files.read(Path::new("/out/bin/main.licenses.txt")).ok();
    (result, arguments, notices.map(|bytes| String::from_utf8(bytes).expect("the notices are UTF-8")))
}

#[test]
fn shipped_libraries_link_after_the_objects_each_before_what_it_takes() {
    let platform = archives_simulated();
    assert_eq!(libraries_shipped(&platform, archives_target(), Path::new(ARCHIVES)), names(&["font", "image", "zip"]));
    let nowhere = libraries_shipped(&platform, archives_target(), Path::new("/nowhere"));
    assert_eq!(nowhere, names(&[]), "no archives are no libraries");
    let (result, arguments, notices) = libraries_link(&platform, &["c", "font", "image"], 0);
    assert_eq!(result, Ok(()));
    let place = |end: &str| {
        let places: Vec<usize> = (0..arguments.len()).filter(|&at| arguments[at].ends_with(end)).collect();
        assert_eq!(places.len(), 1, "`{end}` stands once in {arguments:?}");
        places[0]
    };
    let archives = [place("libfont.a"), place("libimage.a")];
    assert!(archives.iter().all(|&at| place(".0.o") < at && at < place("libzip.a")), "{arguments:?}");
    assert!(place("--gc-sections") < place("-lm") && place("--as-needed") < place("-lm"), "{arguments:?}");
    assert!(place("libzip.a") < place("-lm") && place("-lm") < place("-lpthread"), "{arguments:?}");
    let notices = notices.expect("the notices stand beside the executable");
    assert!(["font", "image", "zip"].iter().all(|name| notices.contains(&format!("{name}'s licence"))), "{notices}");
}

#[test]
fn notices_stand_only_beside_an_executable_that_links_a_library() {
    let platform = archives_simulated();
    assert!(libraries_link(&platform, &["zip"], 0).2.is_some());
    let (result, arguments, notices) = libraries_link(&platform, &["c"], 0);
    assert_eq!((result, notices), (Ok(()), None), "a link of none removes the last link's notices");
    assert!(!arguments.iter().any(|argument| argument.starts_with("-l") || argument.ends_with(".a")), "{arguments:?}");
    let linked = libraries_link(&platform, &["zip"], 0).2;
    assert!(linked.is_some());
    for libraries in [&["font"][..], &["c"]] {
        let (result, _, notices) = libraries_link(&platform, libraries, 1);
        assert!(matches!(result, Err(LinkError::Failed { .. })), "{result:?}");
        assert_eq!(notices, linked, "a failed link of {libraries:?} leaves the last executable's notices");
        assert!(platform.files.exists(Path::new("/out/bin/main")), "and the executable");
    }
}

#[test]
fn libraries_that_take_each_other_too_deep_are_an_error() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let directory = Path::new(ARCHIVES).join(archives_target().archives_directory);
    for depth in 1..=65 {
        let library = directory.join(format!("l{depth}"));
        let link = if depth == 65 { String::new() } else { format!("archive l{}\n", depth + 1) };
        platform.files.write(&library.join("link"), link.as_bytes()).expect("the simulated file system writes");
        platform.files.write(&library.join("licences.txt"), b"").expect("the simulated file system writes");
    }
    let read = |name: &str| libraries_read(&platform, archives_target(), Path::new(ARCHIVES), &names(&[name]));
    assert!(read("l2").is_ok(), "64 libraries nest");
    match read("l1") {
        Err(LinkError::Library { name, message }) => {
            assert_eq!(name, "l65", "{message}");
            assert!(message.contains("`l64`"), "{message}");
        }
        other => panic!("65 nested libraries gave {other:?}"),
    }
}

#[test]
fn a_shipped_library_that_does_not_read_is_named() {
    let platform = archives_simulated();
    let read = |name: &str| libraries_read(&platform, archives_target(), Path::new(ARCHIVES), &names(&[name]));
    match read("gone") {
        Err(LinkError::Library { name, message }) => assert!(name == "gone" && message.contains("link"), "{message}"),
        other => panic!("a missing library gave {other:?}"),
    }
    let link = Path::new(ARCHIVES).join("x86_64-linux-glibc/zip/link");
    platform.files.write(&link, b"-lpthread\n").expect("the simulated file system writes");
    match read("font") {
        Err(LinkError::Library { name, message }) => {
            assert!(name == "zip" && message.contains("-lpthread"), "{message}")
        }
        other => panic!("a `link` file of another form gave {other:?}"),
    }
}

/// `nya build release` of `source` as `BUILD_DIRECTORY/<case>/main.nl` through `cli::run`; the executable.
fn release_built(platform: &Platform, case: &str, source: &[u8]) -> Vec<u8> {
    let directory = Path::new(BUILD_DIRECTORY).join(case);
    let path = directory.join("main.nl");
    platform.files.write(&path, source).expect("the source writes");
    let executable = directory.join("out/bin/main");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let path_word = path.to_str().expect("the case path is UTF-8").to_owned();
    let arguments = ["build".to_owned(), path_word, "release".to_owned()];
    assert_eq!(cli::run(&arguments, platform), 0, "nya build release of {case}");
    platform.files.read(&executable).expect("the executable is written")
}

#[test]
fn r197_a_dead_branch_and_an_unreached_function_cost_nothing_in_the_executable() {
    let with_dead_code = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    io.println(\"live\");
    if build.target.os == .windows {
        console_attach();
    }
};

const console_attach := fn() {
    io.println(\"attached a windows console\");
};

const subsystem_unused := fn() {
    io.println(\"a subsystem nothing calls\");
};
";
    let without = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    io.println(\"live\");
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
