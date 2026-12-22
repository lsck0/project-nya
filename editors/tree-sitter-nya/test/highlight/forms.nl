scope forms;

const run := fn() {
    if ready { start(); } else { stop(); }
//  ^ keyword.conditional
//                        ^ keyword.conditional
    for item in items { use(item); }
//  ^ keyword.repeat
//           ^ keyword
//                      ^ function.call
};
