scope forms;

const run := fn() {
    if ready { start(); } else { stop(); }
//  ^ keyword.conditional
//                        ^ keyword.conditional
    if done: return;
//  ^ keyword.conditional
//           ^ keyword.return
    for item in items { use(item); }
//  ^ keyword.repeat
//           ^ keyword
//                      ^ function.call
};

const pick := fn() {
    switch found {
        case whole @ .some(value): use(whole);
//      ^ keyword
//                 ^ operator
//                    ^ constant
//                                 ^ function.call
        case _: {};
    }
};
