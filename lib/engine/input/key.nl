//! The keys of a keyboard, by the name each has on the US layout, and what a person reads for one. The numbers are the USB
//! usage of the place, which is SDL's scancode, so a recording and a settings file mean the same key on every system.
scope key;

const convert := scope "std/convert";
const meta := scope "std/meta";
const text := scope "std/text";

/// Open, since a keyboard has keys nobody named.
pub const Key := enum open u16 {
    unknown = 0;
    a = 4;
    b;
    c;
    d;
    e;
    f;
    g;
    h;
    i;
    j;
    k;
    l;
    m;
    n;
    o;
    p;
    q;
    r;
    s;
    t;
    u;
    v;
    w;
    x;
    y;
    z;
    digit_1;
    digit_2;
    digit_3;
    digit_4;
    digit_5;
    digit_6;
    digit_7;
    digit_8;
    digit_9;
    digit_0;
    enter;
    escape;
    backspace;
    tab;
    space;
    minus;
    equals;
    left_bracket;
    right_bracket;
    backslash;
    hash;
    semicolon;
    apostrophe;
    grave;
    comma;
    period;
    slash;
    caps_lock;
    f1;
    f2;
    f3;
    f4;
    f5;
    f6;
    f7;
    f8;
    f9;
    f10;
    f11;
    f12;
    print_screen;
    scroll_lock;
    pause;
    insert;
    home;
    page_up;
    delete;
    end;
    page_down;
    right;
    left;
    down;
    up;
    number_lock;
    keypad_divide;
    keypad_multiply;
    keypad_minus;
    keypad_plus;
    keypad_enter;
    keypad_1;
    keypad_2;
    keypad_3;
    keypad_4;
    keypad_5;
    keypad_6;
    keypad_7;
    keypad_8;
    keypad_9;
    keypad_0;
    keypad_period;
    less;
    application;
    power;
    keypad_equals;
    f13;
    f14;
    f15;
    f16;
    f17;
    f18;
    f19;
    f20;
    f21;
    f22;
    f23;
    f24;
    execute;
    help;
    menu;
    select;
    stop;
    again;
    undo;
    cut;
    copy;
    paste;
    find;
    mute;
    volume_up;
    volume_down;
    left_control = 224;
    left_shift;
    left_alt;
    left_super;
    right_control;
    right_shift;
    right_alt;
    right_super;
    alt_graph = 257;
    sleep;
    wake;
    media_play = 262;
    media_pause;
    media_record;
    media_fast_forward;
    media_rewind;
    media_next;
    media_previous;
    media_stop;
    media_eject;
    media_play_pause;
    media_select;
    browser_search = 280;
    browser_home;
    browser_back;
    browser_forward;
    browser_stop;
    browser_refresh;
    browser_bookmarks;
};

/// One more than the highest number a key has.
pub const KEYS_MAX: u64 = 512;

/// Set in SDL's keycode where it is a place with no character, the place in the bits below.
const PLACE_BIT: u32 = 1 << 30;

/// The characters of the US layout that are no letter and no digit, each with its key.
const CHARACTERS: (char, Key)[17] = .{
    ('\r', .enter),
    ('\x1b', .escape),
    ('\x08', .backspace),
    ('\t', .tab),
    (' ', .space),
    ('\x7f', .delete),
    ('-', .minus),
    ('=', .equals),
    ('[', .left_bracket),
    (']', .right_bracket),
    ('\\', .backslash),
    ('#', .hash),
    (';', .semicolon),
    ('\'', .apostrophe),
    ('`', .grave),
    (',', .comma),
    ('.', .period),
};

/// The key that stands for the character or place `symbol`, SDL's keycode. `.unknown` for a character the US layout has
/// no key of its own for, an é or an ö, which `event.Key.symbol` still tells.
pub const of_symbol := fn(symbol: u32) -> Key {
    if (symbol & PLACE_BIT) != 0 {
        return of_place(symbol ^ PLACE_BIT);
    }
    if symbol >= u32.('a') and symbol <= u32.('z') {
        return of_place(meta.enum_value(Key.a) + symbol - u32.('a'));
    }
    if symbol >= u32.('1') and symbol <= u32.('9') {
        return of_place(meta.enum_value(Key.digit_1) + symbol - u32.('1'));
    }
    if symbol == u32.('0') {
        return .digit_0;
    }
    if symbol == u32.('/') {
        return .slash;
    }
    for (character, key) in CHARACTERS {
        if u32.(character) == symbol {
            return key;
        }
    }
    return .unknown;
};

/// By SDL's scancode.
pub const of_place := fn(place: u32) -> Key {
    let .some(number) := convert.checked(u16, place) else {
        return .unknown;
    };
    if number >= KEYS_MAX {
        return .unknown;
    }
    return Key.from_value(number).or(.unknown);
};

/// The name in code, `left_shift`, by which a settings file writes a key; empty for one nobody named.
pub const Key.name := fn(key: Key) -> String {
    let number := convert.exact(u64, meta.enum_value(key));
    if number >= KEYS_MAX or NAME_SLOTS[number] == 0 {
        return "";
    }
    return meta.type_info(Key).variants[u64.(NAME_SLOTS[number]) - 1].name;
};

/// For each key number, one more than the place of its variant among `meta.values(Key)`, 0 where nobody named it.
const NAME_SLOTS: u16[KEYS_MAX] = name_slots_make();

const name_slots_make := fn() -> u16[KEYS_MAX] {
    let mut slots: u16[KEYS_MAX] = .{};
    let named := meta.values(Key);
    for index in 0 .. named.count {
        slots[convert.exact(u64, meta.enum_value(named[index]))] = convert.exact(u16, index + 1);
    }
    return slots;
};

pub const Key.from_name := fn(name: String) -> ?Key {
    let named := meta.values(Key);
    for index in 0 .. named.count {
        if meta.type_info(Key).variants[index].name == name {
            return .some(named[index]);
        }
    }
    return .none;
};

/// What stands on the key: `Space`, `Left shift`, `A`, `1`, `;`.
pub const Key.label := fn(key: Key) -> String {
    let name := key.name();
    if name.count == 0 {
        return f"Key {meta.enum_value(key)}";
    }
    if let .some(digit) := text.strip_prefix(name, "digit_") {
        return digit;
    }
    for (character, known) in CHARACTERS {
        if known == key and u32.(character) > u32.(' ') and u32.(character) < 0x7F {
            return f"{character}";
        }
    }
    if key == .slash {
        return "/";
    }
    let first := text.to_ascii_upper(name.bytes()[0]);
    let words := text.replace(context.temporary, name[1..], "_", " ").or(name[1..]);
    return f"{char.(first)}{words}";
};
