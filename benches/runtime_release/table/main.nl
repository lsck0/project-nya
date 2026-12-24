//! A hash table of counts with open addressing over a slice of structs.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut Slot;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Slot := struct {
    key: u64;
    count: u64;
};

const SLOTS: u64 = 4096;

const count_add := fn(slots: Slice(*mut Slot), key: u64) -> u64 {
    let mut index := (key ^ (key / 128)) % slots.count;
    loop {
        let slot := &mut slots[index];
        if slot.key == key {
            slot.count = slot.count + 1;
            return slot.count;
        }
        if slot.key == 0 {
            slot.key = key;
            slot.count = 1;
            return 1;
        }
        index = (index + 1) % slots.count;
    }
};

const main := fn() {
    let slots := Slice(*mut Slot).{ start = calloc(SLOTS, 16), count = SLOTS };
    let mut most: u64 = 0;
    let mut round: u32 = 0;
    while round < 100000 {
        let count := count_add(slots, u64.(rand() % 3000) + 1);
        if count > most {
            most = count;
        }
        round = round + 1;
    }
    print_number(most);
};
