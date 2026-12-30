//! A state machine over a union, a tagged union in C.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Event := union {
    digit: u32;
    letter: u32;
    space;
    end;
};

const Machine := struct {
    number: u32;
    numbers: u32;
    words: u32;
    is_word: b8;
};

const event_of := fn(code: u32) -> Event {
    if code < 10 {
        return .digit(code);
    }
    if code < 26 {
        return .letter(code - 10);
    }
    if code < 31 {
        return .space;
    }
    return .end;
};

const step := fn(machine: *mut Machine, event: Event) {
    switch event {
        case .digit(value): {
            machine.number = (machine.number * 10 + value) & 65535;
        };
        case .letter(value): {
            if machine.is_word == false {
                machine.words = machine.words + 1;
            }
            machine.is_word = true;
            machine.number = machine.number ^ value;
        };
        case .space: {
            machine.is_word = false;
        };
        case .end: {
            machine.numbers = machine.numbers + machine.number;
            machine.number = 0;
            machine.is_word = false;
        };
    }
};

const main := fn() {
    let mut machine: Machine = .{ number = 0, numbers = 0, words = 0, is_word = false };
    let mut state: u32 = rand() % 65536;
    let mut round: u32 = 0;
    while round < 200000 {
        state = (state * 25173 + 13849) % 65536;
        step(&mut machine, event_of(state / 2048));
        round = round + 1;
    }
    print_number(u64.(machine.numbers) + u64.(machine.words));
};
