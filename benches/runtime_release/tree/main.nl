//! A binary search tree through pointers.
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
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut Node;

/// A search tree's node; the empty tree is a node of its own, whose children are itself.
const Node := struct {
    key: u32;
    count: u32;
    left: *mut Node;
    right: *mut Node;
};

const insert := fn(root: *mut Node, empty: *mut Node, fresh: *mut Node, key: u32) -> u64 {
    let mut node := root;
    loop {
        if key == node.key {
            node.count = node.count + 1;
            return 0;
        }
        if key < node.key {
            if node.left.count == 0 {
                node.left = fresh;
                break;
            }
            node = node.left;
        } else {
            if node.right.count == 0 {
                node.right = fresh;
                break;
            }
            node = node.right;
        }
    }
    *fresh = .{ key = key, count = 1, left = empty, right = empty };
    return 1;
};

const depth := fn(node: *Node) -> u64 {
    if node.count == 0 {
        return 0;
    }
    let left := depth(node.left);
    let right := depth(node.right);
    if left > right {
        return left + 1;
    }
    return right + 1;
};

const main := fn() {
    let nodes := calloc(20002, 24);
    let root := meta.element(nodes, 1);
    *root = .{ key = 32768, count = 1, left = nodes, right = nodes };
    let mut used: u64 = 2;
    let mut state: u32 = rand() % 65536;
    let mut round: u32 = 0;
    while round < 20000 {
        state = (state * 25173 + 13849) % 65536;
        used = used + insert(root, nodes, meta.element(nodes, used), state);
        round = round + 1;
    }
    print_number(used * 1000 + depth(root));
};
