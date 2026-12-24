// A binary search tree through pointers.
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

static void print_number(uint64_t number) {
    if (number >= 10) {
        print_number(number / 10);
    }
    (void)write(1, &"0123456789"[number % 10], 1);
}

// A search tree's node; the empty tree is a node of its own, whose children are itself.
typedef struct Node {
    uint32_t key;
    uint32_t count;
    struct Node *left;
    struct Node *right;
} Node;

static uint64_t insert(Node *root, Node *empty, Node *fresh, uint32_t key) {
    Node *node = root;
    for (;;) {
        if (key == node->key) {
            node->count = node->count + 1;
            return 0;
        }
        if (key < node->key) {
            if (node->left->count == 0) {
                node->left = fresh;
                break;
            }
            node = node->left;
        } else {
            if (node->right->count == 0) {
                node->right = fresh;
                break;
            }
            node = node->right;
        }
    }
    *fresh = (Node){ .key = key, .count = 1, .left = empty, .right = empty };
    return 1;
}

static uint64_t depth(const Node *node) {
    if (node->count == 0) {
        return 0;
    }
    uint64_t left = depth(node->left);
    uint64_t right = depth(node->right);
    if (left > right) {
        return left + 1;
    }
    return right + 1;
}

int main(void) {
    Node *nodes = calloc(20002, 24);
    Node *root = &nodes[1];
    *root = (Node){ .key = 32768, .count = 1, .left = nodes, .right = nodes };
    uint64_t used = 2;
    uint32_t state = (uint32_t)rand() % 65536;
    uint32_t round = 0;
    while (round < 20000) {
        state = (state * 25173 + 13849) % 65536;
        used = used + insert(root, nodes, &nodes[used], state);
        round = round + 1;
    }
    print_number(used * 1000 + depth(root));
}
