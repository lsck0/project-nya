/**
 * @file The nya grammar, R-007: the parser's differential oracle and the editors' highlighting. It knows no
 * precedence groups: an operator chain stays one flat node, and a form with words and blocks is a generic
 * `word {block}` sequence opened by its leading word, R-270, so a new `std` operator or word pattern needs no change
 * here. Tokens follow the lexer of R-122 and R-262.
 * @license MIT
 */

/** The symbol characters of R-257 but `/`, which joins a run only when no second `/` follows it. */
const SYMBOL = "[+\\-*%<>=!?&|^~]";
const SYMBOL_BUT_EQUAL = "[+\\-*%<>!?&|^~]";
/** One more byte of a symbol run: a symbol character, `/` before one, or `$` between two, as in `<$>`. */
const SYMBOL_PART = `(?:${SYMBOL}|/${SYMBOL}|\\$${SYMBOL})`;

/**
 * A run of symbol characters, one operator token, R-257; a lone `=` is the language's own and never an operator. One
 * after a single `.` names an operator no scope may declare, `(_ .+ _)`, which the checker reports, R-192.
 */
const OPERATOR = new RegExp(
  [
    `(?:${SYMBOL_BUT_EQUAL}|/${SYMBOL})${SYMBOL_PART}*`,
    `=${SYMBOL_PART}+`,
    "/",
    `:(?:${SYMBOL_BUT_EQUAL}|/${SYMBOL})${SYMBOL_PART}*`,
    `\\.\\.(?:${SYMBOL}|/${SYMBOL}|\\.)*`,
    `\\.${SYMBOL}${SYMBOL_PART}*`,
  ].join("|"),
);

const WORD_CHARACTER = "[A-Za-z0-9_]";
const DECIMAL_REST = `(?:${WORD_CHARACTER}|[eE][+\\-])*`;
const HEXADECIMAL_REST = `(?:${WORD_CHARACTER}|[pP][+\\-])*`;

/**
 * R-262's one wide number token: a digit, then digits, letters and `_`, one `.` before a digit or, in a `0x` token,
 * before hexadecimal digits, `_` between two of them, ending in `p`, and a sign right after the exponent letter, `e`
 * or `p`.
 */
const NUMBER = new RegExp(
  [
    `0[xX]${HEXADECIMAL_REST}(?:\\.(?:[0-9]|[0-9A-Fa-f]+(?:_[0-9A-Fa-f]+)*[pP][+\\-]?)${HEXADECIMAL_REST})?`,
    `[1-9]${DECIMAL_REST}(?:\\.[0-9]${DECIMAL_REST})?`,
    `0(?:(?:[A-WYZa-wyz0-9_]|[eE][+\\-])${DECIMAL_REST}(?:\\.[0-9]${DECIMAL_REST})?|\\.[0-9]${DECIMAL_REST})?`,
  ].join("|"),
);

/** A name, whose parts a `\` and spaces may set apart, `size\   _x`, R-122. */
const IDENTIFIER = /[A-Za-z_][A-Za-z0-9_]*(?:\\ +[A-Za-z0-9_]+)*/;

/** The fixed compound assignments of R-116. */
const COMPOUND_ASSIGNMENTS = ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];

/** The reserved words of R-122, never a name; the words after `limit`, as `iterations`, are its clause's own. */
const RESERVED_WORDS = [
  "scope", "const", "let", "mut", "pub", "fn", "struct", "union", "distinct", "switch", "case", "loop", "limit",
  "break", "continue", "return", "defer", "asm", "quote", "requires", "block", "enum", "as",
  "if", "else", "while", "for", "in", "unroll", "and", "or", "not", "is", "with", "tail", "true", "false",
];

/** The marks that follow the scope line they annotate instead of standing before it, R-073, R-238. */
const SCOPE_MARK_NAMES = ["single", "override_syntax"];

/** The reserved leading words that open a form nested in another, R-270; `switch` and `loop` nest as themselves. */
const NESTED_FORM_WORDS = ["if", "for", "while", "tail"];

/** The reserved leading words that open a form where a statement or a value starts, R-270. */
const LEADING_FORM_WORDS = [...NESTED_FORM_WORDS, "with"];

/**
 * The rules of a form from its leading word to the `:` and the `body` behind it, R-270, under names that end in
 * `suffix`: a use ends in a statement that leaves, the name of an operator in a hole.
 */
const shortFormRules = (suffix, body) => ({
  [`_form_after_word_${suffix}`]: ($) =>
    choice(
      prec.dynamic(1, seq(field("operand", $._form_operand), $[`_form_after_operand_${suffix}`])),
      seq(field("operand", choice($.switch_expression, $.loop_expression)), $[`_form_after_block_${suffix}`]),
      seq(alias($._word_name, $.word), $[`_form_after_second_word_${suffix}`]),
      seq(alias($._word_reserved, $.word), $[`_form_after_word_${suffix}`]),
      seq($.limit_clause, $[`_form_after_operand_${suffix}`]),
      seq($._form_block, $[`_form_after_block_${suffix}`]),
    ),
  [`_form_after_second_word_${suffix}`]: ($) =>
    choice(
      seq(alias($._word_reserved, $.word), $[`_form_after_word_${suffix}`]),
      seq(field("operand", $._form_operand_unnamed), $[`_form_after_operand_${suffix}`]),
      seq(field("operand", choice($.switch_expression, $.loop_expression)), $[`_form_after_block_${suffix}`]),
    ),
  [`_form_after_operand_${suffix}`]: ($) =>
    choice(
      seq($.word, $[`_form_after_word_${suffix}`]),
      seq($.limit_clause, $[`_form_after_operand_${suffix}`]),
      seq($._form_block, $[`_form_after_block_${suffix}`]),
      seq(alias(":", $.word), field("body", body($))),
    ),
  [`_form_after_block_${suffix}`]: ($) =>
    seq(alias($._word_after_block, $.word), $[`_form_after_word_${suffix}`]),
});

/** The words that join the operands of the parentheses in a clause, R-084. */
const ALTERNATIVES_WORDS = ["and", "or", "is", "in"];

/** The precedence of a type that ends a result over the same type as an operand, which takes its clauses, R-240. */
const RESULT = 3;

module.exports = grammar({
  name: "nya",

  extras: ($) => [/[ \t\n\r]/, $.comment, $.doc_comment, $.file_comment],

  word: ($) => $.identifier,

  // After `.` any word is a field name, keywords included, R-257.
  reserved: {
    global: (_) => RESERVED_WORDS,
    member: (_) => [],
  },

  inline: ($) => [$._suffixed, $._operand],

  conflicts: ($) => [
    [$._form_after_word_closed, $._form_after_word_open],
    [$._form_after_operand_closed, $._form_after_operand_open],
    [$._form_after_block_closed, $._form_after_block_open],
    [$._annotation, $.marked_block],
    [$._requirement_chain_after_operand, $.postfix_expression],
    [$._let_chain_after_operand, $.postfix_expression],
    [$.limit_clause],
    [$._form_chain_after_operand],
    [$._form_chain_after_operator],
    [$._operator_chain_after_operand, $._value_chain_after_operand, $._form_chain_after_operand],
    [$._form_chain],
    [$._operator_chain_after_operand, $._value_chain_after_operand, $._form_chain],
    [$._form_chain_unnamed],
    [$._word_name, $._form_value],
    [$._word_name, $._form_chain, $.postfix_expression],
    [$._word_reserved, $._operator_chain_after_operand, $._value_chain_after_operand],
    [$._word_reserved, $._value_chain_after_operand],
    [$._value_chain_after_operand, $._form_chain],
    [$._operator_chain_after_operand, $._form_chain],
    [$._value_chain_after_operator, $._form_chain_after_operator],
    [$._operator_chain_after_operator, $._form_chain_after_operator],
    [$._operator_chain_after_operator, $._value_chain_after_operator, $._form_chain_after_operator],
    [$._user_form_closed, $._user_form_open, $._value],
    [$.tag, $.postfix_expression],
    [$._value_chain_after_operand, $._form_chain_after_operand],
    [$._operator_chain_after_operand, $._form_chain_after_operand],
    [$._form_after_second_word_closed, $._form_after_second_word_open],
    [$.type_requirement, $._shape_chain, $.postfix_expression],
    [$.type_requirement, $._shape_chain],
    [$.type_requirement, $._type_chain, $._shape_chain, $.postfix_expression],
    [$.type_requirement, $._type_chain, $._shape_chain],
    [$.type_requirement, $._type_chain],
    [$._shape_chain_after_operand, $.postfix_expression],
    [$._operator_chain_after_operand, $._value_chain_after_operand, $._form_chain_after_operand, $._tested_chain_after_operand],
    [$._operator_chain_after_operator, $._value_chain_after_operator, $._form_chain_after_operator, $._tested_chain_after_operator],
    [$._operator_chain_after_operand, $._value_chain_after_operand, $._form_chain, $._tested_chain_after_operand],
    [$._word_reserved, $._operator_chain_after_operand, $._value_chain_after_operand, $._tested_chain_after_operand],
    [$.type_requirement, $._form_chain_after_operator],
  ],

  rules: {
    source_file: ($) =>
      seq(optional(seq($.scope_line, repeat(alias($._scope_mark, $.mark)))), repeat($.const_declaration)),

    comment: (_) => token(prec(1, seq("//", /[^\n]*/))),
    doc_comment: (_) => token(prec(2, seq("///", /[^\n]*/))),
    file_comment: (_) => token(prec(2, seq("//!", /[^\n]*/))),

    // ------------------------------------------------------------------------------------------------ declarations

    scope_line: ($) =>
      seq(
        "scope",
        field("name", $.identifier),
        optional(field("parameters", alias($._parameters_immediate, $.parameters))),
        optional($.requires_clause),
        ";",
      ),

    const_declaration: ($) =>
      seq(
        repeat($._annotation),
        optional("pub"),
        "const",
        field("name", choice($.identifier, $.dollar_identifier, $._name_shared, $.whole_pattern)),
        $._binding,
        optional($.requires_clause),
        ";",
      ),

    let_declaration: ($) =>
      seq(
        repeat($._annotation),
        "let",
        optional("mut"),
        field("pattern", choice($._name, $.whole_pattern)),
        $._binding,
        optional($.requires_clause),
        optional(seq("else", field("else", $.block))),
        ";",
      ),

    _binding: ($) =>
      choice(
        seq(":=", field("value", $._value)),
        seq(":", field("type", $._type), optional(seq("=", field("value", $._value)))),
      ),

    /** What a `let` names or takes apart: any operand but a type's own expression, R-122. */
    _name: ($) =>
      choice(
        $.identifier,
        $.dollar_identifier,
        $.number,
        $.string,
        $.prefixed_literal,
        $.character,
        $.boolean,
        $._name_shared,
      ),

    _annotation: ($) => choice($.mark, $.tag),

    /**
     * A mark's name touches its `@` and each `.`, R-073, and may be any word, as `@not`. The `@` and the first name
     * are one token, since a token after `@` cannot both touch it and be told apart by name from the scope's marks.
     */
    mark: ($) =>
      seq(
        field("name", alias(token(seq("@", IDENTIFIER)), $.identifier)),
        repeat(seq(token.immediate("."), field("name", alias(token.immediate(IDENTIFIER), $.identifier)))),
        optional(field("arguments", alias($._arguments_immediate, $.arguments))),
      ),

    /** A mark of the scope, after the scope line; any other mark there, as `@singleton`, is the next declaration's. */
    _scope_mark: ($) =>
      seq(
        field("name", alias(choice(...SCOPE_MARK_NAMES.map((name) => `@${name}`)), $.identifier)),
      ),

    tag: ($) => seq("#", field("value", $._operand)),

    /** A `limit` stands after the `requires`, R-067. */
    _clauses: ($) => prec.right(choice($.requires_clause, seq(optional($.requires_clause), $.limit_clause))),

    requires_clause: ($) => seq("requires", field("condition", $._requirement_value)),

    /** Entries joined by `and`, or the `$bound` a template's quote places, R-268. */
    limit_clause: ($) =>
      seq(
        "limit",
        choice(field("bound", $.dollar_identifier), seq($.limit_entry, repeat(seq("and", $.limit_entry)))),
      ),

    limit_entry: ($) => prec.right(
        choice(
          // The whole clause in an operator's name, which takes no bound, `(while _ limit _ {_})`.
          field("kind", $._hole),
          seq(
            field("kind", $.identifier),
            optional(field("bound", choice($._operand, alias($._let_chain, $.operator_chain)))),
          ),
        ),
      ),

    /** A membership test, R-084, whose shape ends at an `and` or an `or`. */
    type_requirement: ($) =>
      seq(
        field("type", $._operand),
        ":",
        field("shape", choice($._operand, alias($._shape_chain, $.operator_chain))),
      ),

    // ----------------------------------------------------------------------------------------------------- types

    struct_type: ($) => prec.right(seq(structBody($), optional($._clauses))),

    field_declaration: ($) =>
      seq(
        repeat($._annotation),
        field("name", $.identifier),
        ":",
        field("type", $._type),
        optional(seq("=", field("default", $._value))),
        ";",
      ),

    union_type: ($) => prec.right(seq(unionBody($), optional($._clauses))),

    variant_declaration: ($) =>
      seq(repeat($._annotation), field("name", $.identifier), optional(seq(":", field("payload", $._type))), ";"),

    enum_type: ($) => prec.right(seq(enumBody($), optional($._clauses))),

    enumerator: ($) =>
      seq(repeat($._annotation), field("name", $.identifier), optional(seq("=", field("value", $._value))), ";"),

    /** A distinct type is no left operand of a symbol, as no type is; a `pub` makes its conversions public, R-044. */
    distinct_type: ($) =>
      prec.right(
        seq(
          distinctBody($, choice($._operand, alias($._prefix_chain, $.operator_chain))),
          optional($._clauses),
        ),
      ),

    /** Prefix operators and their operand, `*mut u8`, which no infix operator goes on. */
    _prefix_chain: ($) => prec.right(1, seq(repeat1(seq($.operator, optional("mut"))), $._operand)),

    scope_literal: ($) => seq("scope", "{", repeat($.const_declaration), "}"),

    import_expression: ($) => seq("scope", field("path", $.string)),

    scope_type: (_) => prec(-1, "scope"),

    // ------------------------------------------------------------------------------------------------- functions

    function_literal: ($) =>
      prec.right(
        seq(
          "fn",
          optional(field("captures", alias($._captures_immediate, $.captures))),
          field("parameters", $.parameters),
          optional(
            choice(
              seq($._function_result, optional($._clauses), optional(field("body", $.block))),
              seq($._clauses, optional(field("body", $.block))),
              field("body", $._value),
            ),
          ),
        ),
      ),

    _function_result: ($) =>
      seq(
        "->",
        optional(seq(field("result_name", $.identifier), ":")),
        repeat($._annotation),
        field(
          "result",
          choice(
            $._operand,
            alias($._result_chain, $.operator_chain),
            $._result_type,
          ),
        ),
      ),

    /**
     * What ends a result: a function type, or a type without the clauses after it, which are the function's, R-240.
     */
    _result_type: ($) => choice(alias($._function_type, $.function_literal), $._type_unbounded),
    _type_unbounded: ($) =>
      choice(
        alias($._result_struct, $.struct_type),
        alias($._result_union, $.union_type),
        alias($._result_enum, $.enum_type),
        alias($._result_distinct, $.distinct_type),
      ),
    _result_struct: ($) => prec.right(RESULT, structBody($)),
    _result_union: ($) => prec.right(RESULT, unionBody($)),
    _result_enum: ($) => prec.right(RESULT, enumBody($)),
    _result_distinct: ($) =>
      prec.right(
        RESULT,
        distinctBody(
          $,
          choice(
            $._operand,
            $._type_unbounded,
            alias($._prefix_chain, $.operator_chain),
            alias($._result_prefix_chain, $.operator_chain),
          ),
        ),
      ),
    _result_prefix_chain: ($) => prec.right(RESULT, seq(repeat1(seq($.operator, optional("mut"))), $._type_unbounded)),

    /** A function type as another's result: the clauses and the body after it are the outer function's. */
    _function_type: ($) =>
      prec.right(
        seq(
          "fn",
          optional(field("captures", alias($._captures_immediate, $.captures))),
          field("parameters", $.parameters),
          optional($._function_result),
        ),
      ),

    /** A function type, or a function literal after an operator, its body in braces, R-219. */
    _function_operand: ($) =>
      prec.right(
        seq(
          "fn",
          optional(field("captures", alias($._captures_immediate, $.captures))),
          field("parameters", $.parameters),
          optional($._function_result),
          optional($._clauses),
          optional(field("body", $.block)),
        ),
      ),

    parameters: ($) => seq("(", optional(commaSeparated($.parameter)), ")"),

    /** A type constructor's parameters touch its keyword, `struct(T: type)`, so `distinct (A, B)` keeps a tuple. */
    _parameters_immediate: ($) => seq(token.immediate("("), optional(commaSeparated($.parameter)), ")"),

    parameter: ($) =>
      seq(
        repeat($._annotation),
        field("pattern", $._chain_or_operand),
        optional(seq(":", field("type", $._type))),
        optional(seq("=", field("default", $._value))),
      ),

    captures: ($) => seq("[", optional(commaSeparated($.capture)), "]"),

    _captures_immediate: ($) => seq(token.immediate("["), optional(commaSeparated($.capture)), "]"),

    capture: ($) => seq(optional("mut"), field("name", $.identifier)),

    // ---------------------------------------------------------------------------------------------- statements

    block: ($) => seq("{", repeat($._statement), optional($._value), "}"),

    _statement: ($) =>
      choice(
        $.const_declaration,
        $.let_declaration,
        $.return_statement,
        $.break_statement,
        $.continue_statement,
        $.defer_statement,
        $.assignment,
        $.expression_statement,
        alias($._short_form_statement, $.expression_statement),
        $._block_ended,
      ),

    /** What ends in a block and so needs no `;`, R-027. */
    _block_ended: ($) =>
      prec(
        1,
        choice(
          alias($._user_form_closed, $.form),
          alias($._reserved_form_closed, $.form),
          $.switch_expression,
          $.loop_expression,
          $.labeled_block,
          $.block,
          $.capture_block,
          $.asm_expression,
          $.marked_block,
        ),
      ),

    expression_statement: ($) =>
      seq(
        choice(
          $._operand,
          alias($._value_chain, $.operator_chain),
          alias($._user_form_open, $.form),
          alias($._reserved_form_open, $.form),
          $.function_literal,
          $.quote_expression,
        ),
        ";",
      ),

    assignment: ($) =>
      seq(
        field("left", $._chain_or_operand),
        field("operator", choice("=", ...COMPOUND_ASSIGNMENTS)),
        field("right", $._value),
        ";",
      ),

    _inline_assignment: ($) =>
      seq(field("left", $._chain_or_operand), field("operator", "="), field("right", $._value)),

    return_statement: ($) => seq("return", optional(field("value", $._value)), ";"),

    break_statement: ($) =>
      seq("break", optional(seq(field("label", $.identifier), optional(field("value", $._value)))), ";"),

    continue_statement: ($) => seq("continue", optional(field("label", $.identifier)), ";"),

    defer_statement: ($) => choice($._defer_open, $._defer_closed),

    _defer_open: ($) =>
      seq(
        $._defer_head,
        field(
          "statement",
          choice($.assignment, $.expression_statement, alias($._short_form_statement, $.expression_statement)),
        ),
      ),
    /** A deferred block, which needs no `;` of its own, R-027. */
    _defer_closed: ($) => seq($._defer_head, field("statement", $._block_ended)),
    _defer_head: ($) => seq("defer", optional(field("condition", alias($._arguments_immediate, $.arguments)))),

    marked_block: ($) => seq(repeat1($.mark), field("body", $.block)),

    // ----------------------------------------------------------------------------------------- core expressions

    switch_expression: ($) =>
      seq("switch", field("value", $._head), "{", repeat($.case_arm), "}"),

    case_arm: ($) =>
      seq(
        "case",
        field("pattern", $._case_pattern),
        repeat(seq(",", field("pattern", $._case_pattern))),
        optional(seq("if", field("guard", $._guard))),
        ":",
        $._arm_body,
      ),

    _case_pattern: ($) => choice($._head, alias($._reserved_form_open, $.form), $.whole_pattern),

    /** The one `;` that ends an arm, R-046: after a value or a block, or a statement's own. */
    _arm_body: ($) =>
      choice(
        seq(field("body", choice($._value, alias($._defer_closed, $.defer_statement))), ";"),
        field(
          "body",
          choice(
            $.const_declaration,
            $.let_declaration,
            $.return_statement,
            $.break_statement,
            $.continue_statement,
            alias($._defer_open, $.defer_statement),
            $.assignment,
            alias($._short_form_statement, $.expression_statement),
          ),
        ),
      ),

    /** `name @ pattern`, which names the whole value, R-212; the `@` of a mark touches its name. */
    whole_pattern: ($) =>
      seq(
        field("name", $.identifier),
        "@",
        field("pattern", choice($._chain_or_operand, $.whole_pattern)),
      ),

    /** The same as a form's operand, whose chain ends at a word of the form, as `for whole @ (a, b) in pairs`. */
    _form_whole_pattern: ($) =>
      seq(
        field("name", $.identifier),
        "@",
        field(
          "pattern",
          choice($._operand, alias($._form_chain, $.operator_chain), alias($._form_whole_pattern, $.whole_pattern)),
        ),
      ),

    /** A scrutinee or a pattern: a `{` ends it, and only a reserved word opens a form in it, R-270. */
    _head: ($) =>
      choice(
        $._chain_or_operand,
        alias($._reserved_form_closed, $.form),
        $.switch_expression,
        $.loop_expression,
      ),

    /** Conditions joined by `and`, R-276. */
    _guard: ($) =>
      choice(
        $._operand,
        $.let_condition,
        $._guard_form,
        alias($._guard_chain, $.operator_chain),
        alias($._guard_joined, $.operator_chain),
      ),
    _guard_joined: ($) =>
      seq(
        $._guard_entry,
        repeat1(seq(alias(choice("and", $._and_after_block), $.word_operator), $._guard_entry)),
      ),
    _guard_entry: ($) => choice($._operand, $.let_condition, $._guard_form, $._guard_chain),
    /** A form that is a whole condition of a guard, as it may be a whole scrutinee, R-270. */
    _guard_form: ($) => choice(alias($._reserved_form_closed, $.form), $.switch_expression, $.loop_expression),

    loop_expression: ($) => seq("loop", optional($.label), optional($.limit_clause), field("body", $.block)),

    labeled_block: ($) => seq("block", $.label, field("body", $.block)),

    label: ($) =>
      seq(
        token.immediate(":"),
        field("name", choice(alias(token.immediate(IDENTIFIER), $.identifier), alias($._dollar_label, $.dollar_identifier))),
      ),

    /** `$label` where a template's quote places its loop's label, R-268. */
    _dollar_label: ($) => seq(token.immediate("$"), field("name", alias(token.immediate(IDENTIFIER), $.identifier))),

    capture_block: ($) => seq(field("captures", $.captures), field("body", $.block)),

    asm_expression: ($) =>
      seq(
        "asm",
        field("arguments", alias($._arguments_immediate, $.arguments)),
        optional(field("operands", $.asm_operands)),
        field("body", $.block),
      ),

    asm_operands: ($) => seq(token.immediate("["), optional(commaSeparated($.asm_operand)), "]"),

    asm_operand: ($) =>
      choice(
        seq(
          field("direction", choice("in", "out", "inout")),
          field("name", $.identifier),
          optional(seq(":", field("type", $._type))),
          optional(seq("=", field("binding", $._value))),
        ),
        seq("clobber", field("name", $.identifier)),
        field("name", $.identifier),
      ),

    quote_expression: ($) => seq("quote", field("body", alias($._quote_block, $.block))),

    /** A quote's code may be one assignment, `quote { $target = 1 }`, R-255, which no other block's value is. */
    _quote_block: ($) =>
      seq("{", repeat($._statement), optional(choice($._value, alias($._last_assignment, $.assignment))), "}"),

    _last_assignment: ($) =>
      seq(
        field("left", $._chain_or_operand),
        field("operator", choice("=", ...COMPOUND_ASSIGNMENTS)),
        field("right", $._value),
      ),

    // ------------------------------------------------------------------------------------------------------ forms

    // A form opens at a leading word; inside it a name where the expression cannot go on is a word, a `{` a block,
    // and after a block a name continues the form only on the line of the closing `}`, R-270. Inside a form only
    // `if`, `for`, `while`, `unroll` and `tail` open a nested form, and `switch` and `loop` nest as themselves. A form
    // that ends in a block closes its statement, R-027, so each form has a closed and an open variant.
    // A chain whose first operand is a name reads as one; only where that fails is the name a word, `f -x { }`.
    _user_form_closed: ($) =>
      prec.dynamic(-1000, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_closed)),
    _user_form_open: ($) =>
      prec.dynamic(-1000, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_open)),
    _reserved_form_closed: ($) =>
      seq(field("leading", choice(...LEADING_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_closed),
    _reserved_form_open: ($) =>
      seq(field("leading", choice(...LEADING_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_open),
    _nested_form_closed: ($) =>
      seq(field("leading", choice(...NESTED_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_closed),
    _nested_form_open: ($) =>
      seq(field("leading", choice(...NESTED_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_open),

    /** `unroll for` opens one skeleton, R-275, never a `for` nested in an `unroll`. */
    _unroll: (_) => prec.right(1, seq("unroll", optional("for"))),

    _form_after_word_closed: ($) =>
      choice(
        prec.dynamic(1, seq(field("operand", $._form_operand), $._form_after_operand_closed)),
        field("operand", alias($._nested_form_closed, $.form)),
        seq(field("operand", choice($.switch_expression, $.loop_expression)), optional($._form_after_block_closed)),
        seq(alias($._word_name, $.word), $._form_after_second_word_closed),
        seq(alias($._word_reserved, $.word), $._form_after_word_closed),
        seq($.limit_clause, $._form_after_operand_closed),
        seq($._form_block, optional($._form_after_block_closed)),
      ),
    // After a word a name is the operand where it can be, `f a b { }`, and so a second word only before an operand that
    // is no name, `f a 3 { }`, or a reserved word, `for a { } b in c { }`.
    _form_after_second_word_closed: ($) =>
      choice(
        seq(alias($._word_reserved, $.word), $._form_after_word_closed),
        seq(field("operand", $._form_operand_unnamed), $._form_after_operand_closed),
        field("operand", alias($._nested_form_closed, $.form)),
        seq(field("operand", choice($.switch_expression, $.loop_expression)), optional($._form_after_block_closed)),
      ),
    _form_after_operand_closed: ($) =>
      choice(
        seq($.word, $._form_after_word_closed),
        seq($.limit_clause, $._form_after_operand_closed),
        seq($._form_block, optional($._form_after_block_closed)),
      ),
    _form_after_block_closed: ($) => seq(alias($._word_after_block, $.word), $._form_after_word_closed),

    _form_after_word_open: ($) =>
      choice(
        prec.dynamic(1, seq(field("operand", $._form_operand), optional($._form_after_operand_open))),
        field("operand", alias($._nested_form_open, $.form)),
        seq(field("operand", choice($.switch_expression, $.loop_expression)), $._form_after_block_open),
        seq(alias($._word_name, $.word), optional($._form_after_second_word_open)),
        seq(alias($._word_reserved, $.word), optional($._form_after_word_open)),
        seq($.limit_clause, optional($._form_after_operand_open)),
        seq($._form_block, $._form_after_block_open),
      ),
    _form_after_second_word_open: ($) =>
      choice(
        seq(alias($._word_reserved, $.word), optional($._form_after_word_open)),
        seq(field("operand", $._form_operand_unnamed), optional($._form_after_operand_open)),
        field("operand", alias($._nested_form_open, $.form)),
        seq(field("operand", choice($.switch_expression, $.loop_expression)), $._form_after_block_open),
      ),
    _form_after_operand_open: ($) =>
      choice(
        seq($.word, optional($._form_after_word_open)),
        seq($.limit_clause, optional($._form_after_operand_open)),
        seq($._form_block, $._form_after_block_open),
      ),
    _form_after_block_open: ($) => seq(alias($._word_after_block, $.word), optional($._form_after_word_open)),

    /** A form that ends in a `:` and one statement that leaves, `if ready: return;`, a statement of its own, R-270. */
    _short_form_statement: ($) =>
      prec(1, choice(alias($._user_form_short, $.form), alias($._reserved_form_short, $.form))),
    _user_form_short: ($) =>
      prec.dynamic(-1000, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_short)),
    _reserved_form_short: ($) =>
      seq(field("leading", choice(...LEADING_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_short),
    ...shortFormRules("short", ($) => $._leaving_statement),
    _leaving_statement: ($) =>
      choice(
        $.return_statement,
        $.break_statement,
        $.continue_statement,
        alias($._leaving_call, $.expression_statement),
      ),
    /** The checker knows whether it returns, R-060. */
    _leaving_call: ($) => seq(choice($.identifier, $.call_expression), ";"),

    /** A form's block, whose captures a `[` after a space opens, `if ready [total] { }`, R-066, R-270. */
    _form_block: ($) => choice(field("block", $.block), prec.dynamic(-3, field("block", $.capture_block))),

    /**
     * A form's operand: an expression whose `{` at depth zero ends it. Only a reserved leading word nests a form, which
     * then takes the rest of the outer one, so `else if` nests.
     */
    _form_operand: ($) =>
      choice(
        $._form_value,
        alias($._form_assignment, $.assignment),
        alias($._form_whole_pattern, $.whole_pattern),
      ),

    /** A form's operand that starts with no name standing alone. */
    _form_operand_unnamed: ($) =>
      choice(
        $._operand_unnamed,
        $.let_condition,
        alias($._form_chain_unnamed, $.operator_chain),
        alias($._form_assignment_unnamed, $.assignment),
      ),

    _form_assignment_unnamed: ($) =>
      seq(
        field("left", choice($._operand_unnamed, alias($._form_chain_unnamed, $.operator_chain))),
        field("operator", "="),
        field("right", $._form_value),
      ),

    /** `=` inside a form operand, `with context.clock = &mut simulated {`, R-269. */
    _form_assignment: ($) =>
      seq(
        field("left", choice($._operand, alias($._form_chain, $.operator_chain))),
        field("operator", "="),
        field("right", $._form_value),
      ),

    /** A form's word: a name, or `else`, `in` and `with`, the reserved words that open no nested form, R-270. */
    word: ($) => choice($.identifier, "else", "in", "with"),
    _word_name: ($) => $.identifier,
    _word_reserved: (_) => choice("else", "in", "with"),

    /** The name of the operator of a short form, `(if _: _)`, its body the hole behind the `:`, R-275. */
    _short_form_name: ($) =>
      choice(
        prec.dynamic(-1000, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_name)),
        seq(field("leading", choice(...LEADING_FORM_WORDS, $._unroll)), optional($.label), $._form_after_word_name),
      ),
    ...shortFormRules("name", ($) => $.identifier),

    /** The `and` of a guard behind a form's block, which the next token would take for a word of the form. */
    _and_after_block: (_) => token.immediate(prec(1, /[ \t]*and/)),

    /** The name after a block, on the closing `}`'s line: its leading spaces are part of the token. */
    _word_after_block: (_) => token.immediate(prec(1, /[ \t]*[A-Za-z_][A-Za-z0-9_]*(?:\\ +[A-Za-z0-9_]+)*/)),

    /** `let pattern := value` inside a form or a guard, the value ending at a top-level `and`, R-276. */
    let_condition: ($) =>
      prec.right(
        seq(
          "let",
          field("pattern", choice($._chain_or_operand, $.whole_pattern)),
          ":=",
          field("value", choice($._operand, alias($._let_chain, $.operator_chain))),
        ),
      ),

    // ------------------------------------------------------------------------------------------- flat chains

    _value: ($) =>
      choice(
        $._operand,
        alias($._value_chain, $.operator_chain),
        alias($._user_form_closed, $.form),
        alias($._user_form_open, $.form),
        $._control_form,
        $.function_literal,
      ),

    /** What gives a value by its blocks, which stands behind an operator as it stands alone, R-061. */
    _control_form: ($) =>
      choice(
        alias($._reserved_form_closed, $.form),
        alias($._reserved_form_open, $.form),
        $.switch_expression,
        $.loop_expression,
        $.labeled_block,
        $.block,
        $.capture_block,
        $.asm_expression,
        $.quote_expression,
        $.marked_block,
      ),

    _type: ($) =>
      choice(
        $._operand,
        alias($._type_chain, $.operator_chain),
        alias($._function_operand, $.function_literal),
      ),

    _chain_or_operand: ($) => choice($._operand, $.operator_chain),

    _form_value: ($) => choice($._operand, $.let_condition, alias($._form_chain, $.operator_chain)),

    _requirement_value: ($) =>
      prec.right(choice($._operand, $.type_requirement, alias($._requirement_chain, $.operator_chain))),

    ...chainRules("operator_chain", ($) => $._operand, ["and", "or", "is", "in"]),
    ...chainRules(
      "_value_chain",
      ($) => $._operand,
      ["and", "or", "is", "in"],
      ($) => choice(alias($._function_operand, $.function_literal), $._control_form),
    ),
    ...chainRules(
      "_type_chain",
      ($) => $._operand,
      ["and", "or", "is", "in"],
      ($) => alias($._function_operand, $.function_literal),
    ),
    ...chainRules(
      "_result_chain",
      ($) => $._operand,
      ["and", "or", "is", "in"],
      ($) => $._result_type,
    ),
    ...chainRules("_form_chain", ($) => choice($._operand, $.let_condition), ["and", "or", "is"]),
    _form_chain_unnamed: ($) => chainStart($, "_form_chain", choice($._operand_unnamed, $.let_condition)),
    ...chainRules("_guard_chain", ($) => $._operand, ["or", "is", "in"]),
    ...chainRules("_let_chain", ($) => $._operand, ["or", "is"]),
    ...chainRules("_shape_chain", ($) => $._operand, ["is"]),
    ...chainRules("_requirement_chain", ($) => choice($._operand, $.type_requirement), ["and", "or", "is", "in"]),
    /**
     * A chain that holds a membership test, `(T: Numeric or T == b8)`: what stands before its first test, then the
     * test and any chain after it. One without a test is a `_value_chain`, so no text has two readings.
     */
    _tested_chain: ($) =>
      prec.right(
        choice(
          seq($.type_requirement, $._alternatives_chain_after_operand),
          seq($._operand, $._tested_chain_after_operand),
          seq(spacedOperator($, ["not"]), $._tested_chain_after_operator),
        ),
      ),
    _tested_chain_after_operand: ($) =>
      seq(chainOperator($, ALTERNATIVES_WORDS), $._tested_chain_after_operator),
    _tested_chain_after_operator: ($) =>
      prec.right(
        choice(
          seq(chainOperator($, [...ALTERNATIVES_WORDS, "not"]), $._tested_chain_after_operator),
          seq($._operand, $._tested_chain_after_operand),
          seq($.type_requirement, optional($._alternatives_chain_after_operand)),
        ),
      ),
    ...chainRules(
      "_alternatives_chain",
      ($) => choice($._operand, $.type_requirement),
      ALTERNATIVES_WORDS,
      ($) => choice(alias($._function_operand, $.function_literal), $._control_form),
    ),

    /**
     * An operator that touches what stands before it, R-257. A name an operator touches is no word, R-270: `x!f"s"` is
     * one operand, never the word `x` and an operand `!f"s"`, which `chainStart` ranks below every other reading.
     */
    _touching_operator: (_) => token.immediate(OPERATOR),
    operator: (_) => OPERATOR,

    // ------------------------------------------------------------------------------------------------- operands

    _operand: ($) => choice($.identifier, $._operand_unnamed),

    _operand_unnamed: ($) =>
      choice(
        $.dollar_identifier,
        $.number,
        $.string,
        $.prefixed_literal,
        $.character,
        $.boolean,
        $._name_shared,
        $.struct_type,
        $.union_type,
        $.enum_type,
        $.distinct_type,
        $.scope_literal,
        $.import_expression,
        $.scope_type,
      ),

    _name_shared: ($) =>
      choice(
        $.implicit_member,
        $.struct_literal,
        $.parenthesized_expression,
        $.tuple_expression,
        $.call_expression,
        $.index_expression,
        $.member_expression,
        $.attached_operator,
        $.typed_literal,
      ),

    /** What a suffix follows: an operand, or a postfix operator the suffix's `.` touches, `x!.bytes()`, R-257. */
    _suffixed: ($) => choice($._operand, $.postfix_expression),

    postfix_expression: ($) => prec(0, seq(field("operand", $._operand), field("operator", anyOperator($)))),

    call_expression: ($) =>
      prec(
        2,
        seq(field("function", $._operand), field("arguments", alias($._arguments_immediate, $.arguments))),
      ),

    arguments: ($) => seq("(", optional(commaSeparated($._argument)), ")"),

    _arguments_immediate: ($) => seq(token.immediate("("), optional(commaSeparated($._argument)), ")"),

    /** An argument, a pattern where the callee is a variant, R-212. */
    _argument: ($) => choice($._value, $.whole_pattern),

    index_expression: ($) =>
      prec(2, seq(field("target", $._operand), token.immediate("["), optional(field("index", $._value)), "]")),

    /** The `.` touches the operand before it, R-257, and nothing need touch the field after it, `pair. 1`, R-262. */
    member_expression: ($) =>
      prec(
        2,
        seq(
          field("target", $._suffixed),
          $._touching_dot,
          field("field", choice($._member_name, alias(token(/[0-9]+/), $.number))),
        ),
      ),

    attached_operator: ($) =>
      prec(
        2,
        seq(
          field("target", $._suffixed),
          $._touching_dot,
          field("operator", alias($._operator_name, $.parenthesized_expression)),
        ),
      ),

    /** An operator's name after a type or a scope, `math.(_ + _)`, which holds no pattern, R-192. */
    _operator_name: ($) =>
      seq(
        "(",
        choice(
          $._value,
          alias($._inline_assignment, $.assignment),
          $.let_else_pattern,
          alias($._short_form_name, $.form),
        ),
        ")",
      ),

    typed_literal: ($) =>
      prec(
        2,
        seq(field("type", $._suffixed), $._touching_dot, "{", optional(commaSeparated($._literal_item)), "}"),
      ),

    /** A `.` touching its left operand, never the one that starts an operand, R-257. */
    _touching_dot: (_) => token.immediate("."),

    // Where a name before a `.`, a `(` or a `"` could be a word, what touches it is its own suffix, `f a b.c`.
    struct_literal: ($) => prec.dynamic(-3, seq(".", "{", optional(commaSeparated($._literal_item)), "}")),

    _literal_item: ($) => choice($.field_initializer, $.field_rename, $._argument),

    /** A pattern's `println as say`, R-212; in a literal, which this grammar reads the same, the checker refuses it. */
    field_rename: ($) => seq(field("name", $.identifier), "as", field("new_name", $.identifier)),

    field_initializer: ($) =>
      seq(field("name", choice($.identifier, $.implicit_member)), "=", field("value", $._argument)),

    implicit_member: ($) => prec.dynamic(-3, seq(".", field("name", $._member_name))),

    /** A name after `.`, where any word is a field name, keywords included, R-257. */
    _member_name: ($) => reserved("member", $.identifier),

    /** Only in a clause do parentheses hold a membership test, R-084, which the grammar takes anywhere. */
    parenthesized_expression: ($) =>
      prec.dynamic(
        -3,
        seq(
          "(",
          choice(
            $._argument,
            alias($._inline_assignment, $.assignment),
            $.let_else_pattern,
            alias($._short_form_name, $.form),
            $.type_requirement,
            alias($._tested_chain, $.operator_chain),
          ),
          ")",
        ),
      ),

    /** The name `(let _ := _ else {_})` of the operator behind `let ... else`, R-275. */
    let_else_pattern: ($) =>
      seq("let", $._hole, ":=", $._hole, "else", "{", $._hole, "}"),

    _hole: ($) => alias("_", $.identifier),

    tuple_expression: ($) =>
      prec.dynamic(-3, seq("(", $._tuple_item, ",", optional(commaSeparated($._tuple_item)), ")")),

    _tuple_item: ($) => choice($._argument, $.tuple_field),

    tuple_field: ($) => seq(field("name", $.identifier), ":", field("type", $._type)),

    dollar_identifier: ($) => seq("$", field("name", alias(token.immediate(IDENTIFIER), $.identifier))),

    boolean: (_) => choice("true", "false"),

    // ------------------------------------------------------------------------------------------------- literals

    identifier: (_) => IDENTIFIER,

    number: (_) => token(NUMBER),

    character: (_) => token(seq("'", repeat(choice(/[^'\\\n]/, /\\[^\n]/)), "'")),

    // A text's own tokens outrank the comments', whose `//` it may hold.
    string: ($) =>
      seq('"', repeat(choice(token.immediate(prec(3, /[^"\\]+/)), $.escape_sequence)), token.immediate('"')),

    escape_sequence: (_) => token.immediate(choice(/\\u\{[^}"\n]*\}/, /\\[^u]/, /\\u/)),

    // R-195: a raw text whose one escape is `\"`, holes `{expr}` and `{{` a literal brace; a hole's own braces nest.
    prefixed_literal: ($) =>
      prec.dynamic(3, seq(
        field("prefix", $.identifier),
        token.immediate('"'),
        repeat(choice($.literal_text, $.hole)),
        optional(alias($._hole_unclosed, $.hole)),
        token.immediate('"'),
      )),

    /** `{{` is a token of its own: within a longer one a `{` would let a comment's token run on, `f"// {x}"`. */
    literal_text: (_) =>
      prec.right(repeat1(choice(token.immediate(prec(3, /(?:[^"\\{]|\\"|\\)+/)), token.immediate(prec(3, "{{"))))),

    hole: ($) => seq(token.immediate("{"), repeat($._hole_piece), token.immediate("}")),

    /** A hole the literal's closing `"` cuts short, as the lexer's token does; the literal's macro reports it. */
    _hole_unclosed: ($) => seq(token.immediate("{"), repeat($._hole_piece), optional($._hole_unclosed)),

    _hole_piece: ($) => choice(token.immediate(prec(3, /(?:[^{}"\\]|\\"|\\)+/)), $._hole_braces),

    _hole_braces: ($) => seq(token.immediate("{"), repeat($._hole_piece), token.immediate("}")),
  },
});

/** A type without its clauses, as an operand and as the end of a result. */
function structBody($) {
  return seq(
    "struct",
    optional(field("parameters", alias($._parameters_immediate, $.parameters))),
    "{",
    repeat($.field_declaration),
    "}",
  );
}

function unionBody($) {
  return seq(
    "union",
    optional(field("parameters", alias($._parameters_immediate, $.parameters))),
    optional(field("tag", $.identifier)),
    "{",
    repeat($.variant_declaration),
    "}",
  );
}

function enumBody($) {
  return seq(
    "enum",
    optional(choice(field("backing", $.identifier), seq("open", field("backing", $.identifier)))),
    "{",
    repeat($.enumerator),
    "}",
  );
}

function distinctBody($, base) {
  return seq(
    optional("pub"),
    "distinct",
    optional(field("parameters", alias($._parameters_immediate, $.parameters))),
    field("base", base),
  );
}

/** `rule` one or more times, separated by commas, a trailing comma allowed. */
function commaSeparated(rule) {
  return seq(rule, repeat(seq(",", rule)), optional(","));
}

/**
 * One flat chain of operands and operators, R-269: no two operands touch, and operators may stand alone, `[..]`.
 * `words` are the operators written as words that stand between operands, `not` standing only before one. `last` is
 * what only an operator may stand before, ending the chain. The tail rules recurse to the right, so the chain's node
 * holds every operand and operator as direct children.
 */
function chainRules(name, operand, words, last) {
  const [afterOperand, afterOperator] = chainTails(name);
  return {
    [name]: ($) => chainStart($, name, operand($)),
    [afterOperand]: ($) =>
      name === "_form_chain"
        ? choice(prec.dynamic(-3, chainOperator($, words)), seq(chainOperator($, words), $[afterOperator]))
        : prec.right(seq(chainOperator($, words), optional($[afterOperator]))),
    [afterOperator]: ($) => {
      const operator = chainOperator($, [...words, "not"]);
      const operands = seq(operand($), optional($[afterOperand]));
      // A form's chain may end where another goes on, at an `in` or after an operator standing alone, before a name,
      // so both are read, `f *x in y { }` and `f a |> < b 3 { }`.
      return name === "_form_chain"
        ? choice(
            prec.dynamic(-3, operator),
            seq(operator, $[afterOperator]),
            operands,
          )
        : prec.right(choice(seq(operator, optional($[afterOperator])), operands, ...(last ? [last($)] : [])));
    },
  };
}

/** The chain `name`, its first operand `operand`. */
function chainStart($, name, operand) {
  const [afterOperand, afterOperator] = chainTails(name);
  if (name === "_form_chain") {
    return choice(
      seq(operand, $[afterOperand]),
      seq(spacedOperator($, ["not"]), $[afterOperator]),
      prec.dynamic(-20, seq(alias($._touching_operator, $.operator), $[afterOperator])),
      prec.dynamic(-7, chainOperator($, ["not"])),
    );
  }
  return prec.right(
    choice(seq(operand, $[afterOperand]), seq(spacedOperator($, ["not"]), optional($[afterOperator]))),
  );
}

function chainTails(name) {
  const hidden = name.startsWith("_") ? name : `_${name}`;
  return [`${hidden}_after_operand`, `${hidden}_after_operator`];
}

/** An operator of a chain, touching what stands before it or not. */
function chainOperator($, words) {
  return operatorOrWord($, words, anyOperator($));
}

function spacedOperator($, words) {
  return operatorOrWord($, words, $.operator);
}

function operatorOrWord($, words, operator) {
  const word = words.length > 1 ? choice(...words) : words[0];
  return choice(operator, seq(operator, "mut"), alias(word, $.word_operator));
}

function anyOperator($) {
  return choice($.operator, alias($._touching_operator, $.operator));
}
