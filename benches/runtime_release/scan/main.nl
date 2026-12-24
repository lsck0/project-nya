//! A text scanned for its words and the longest of them, byte by byte through a slice.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut u8;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Words := struct {
    count: u64;
    longest: u64;
};

const words_scan := fn(text: Slice(*u8)) -> Words {
    let mut words: Words = .{ count = 0, longest = 0 };
    let mut length: u64 = 0;
    let mut index: u64 = 0;
    while index < text.count {
        if text[index] == 32 {
            length = 0;
        } else {
            if length == 0 {
                words.count = words.count + 1;
            }
            length = length + 1;
            if length > words.longest {
                words.longest = length;
            }
        }
        index = index + 1;
    }
    return words;
};

const main := fn() {
    let text := Slice(*mut u8).{ start = calloc(16384, 1), count = 16384 };
    let mut index: u64 = 0;
    while index < text.count {
        if rand() % 6 == 0 {
            text[index] = 32;
        } else {
            text[index] = 97;
        }
        index = index + 1;
    }
    let mut total: u64 = 0;
    let mut round: u64 = 0;
    while round < 50 {
        text[round] = 32;
        let words := words_scan(Slice(*u8).{ start = text.start, count = text.count });
        total = total + words.count + words.longest;
        round = round + 1;
    }
    print_number(total);
};
