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

/** A run of symbol characters, one operator token, R-257; a lone `=` is the language's own and never an operator. */
const OPERATOR = new RegExp(
  [
    `(?:${SYMBOL_BUT_EQUAL}|/${SYMBOL})${SYMBOL_PART}*`,
    `=${SYMBOL_PART}+`,
    "/",
    `:${SYMBOL_BUT_EQUAL}${SYMBOL_PART}*`,
    `\\.\\.(?:${SYMBOL}|/${SYMBOL}|\\.)*`,
  ].join("|"),
);

const WORD_CHARACTER = "[A-Za-z0-9_]";
const DECIMAL_REST = `(?:${WORD_CHARACTER}|[eE][+\\-])*`;
const HEXADECIMAL_REST = `(?:${WORD_CHARACTER}|[pP][+\\-])*`;

/**
 * R-262's one wide number token: a digit, then digits, letters and `_`, one `.` before a digit or, in a `0x` token,
 * before hexadecimal digits ending in `p`, and a sign right after the exponent letter, `e` or `p`.
 */
const NUMBER = new RegExp(
  [
    `0[xX]${HEXADECIMAL_REST}(?:\\.(?:[0-9]|[0-9A-Fa-f]+[pP][+\\-]?)${HEXADECIMAL_REST})?`,
    `[1-9]${DECIMAL_REST}(?:\\.[0-9]${DECIMAL_REST})?`,
    `0(?:(?:[A-WYZa-wyz0-9_]|[eE][+\\-])${DECIMAL_REST}(?:\\.[0-9]${DECIMAL_REST})?|\\.[0-9]${DECIMAL_REST})?`,
  ].join("|"),
);

const IDENTIFIER = /[A-Za-z_][A-Za-z0-9_]*/;

/** The fixed compound assignments of R-116. */
const COMPOUND_ASSIGNMENTS = ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];

/** The reserved words of R-122, never a name; the words after `limit`, as `iterations`, are its clause's own. */
const RESERVED_WORDS = [
  "scope", "const", "let", "mut", "pub", "fn", "struct", "union", "distinct", "switch", "case", "loop", "limit",
  "break", "continue", "return", "defer", "asm", "quote", "requires", "block", "enum",
  "if", "else", "while", "for", "in", "unroll", "and", "or", "not", "is", "with", "tail", "true", "false",
];

/** The marks that follow the scope line they annotate instead of standing before it, R-073, R-238. */
const SCOPE_MARK_NAMES = ["single", "override_syntax"];

/** The reserved leading words that open a form where a statement or a value starts, R-270. */
const LEADING_FORM_WORDS = ["if", "for", "while", "unroll", "tail", "with"];

/** The reserved leading words that open a form nested in another, R-270; `switch` and `loop` nest as themselves. */
const NESTED_FORM_WORDS = ["if", "for", "while", "unroll", "tail"];

module.exports = grammar({
  name: "nya",

  extras: ($) => [/[ \t\n\r]/, $.comment, $.doc_comment, $.file_comment],

  word: ($) => $.identifier,

  // After `.` any word is a field name, keywords included, R-257.
  reserved: {
    global: (_) => RESERVED_WORDS,
    member: (_) => [],
  },

  conflicts: ($) => [
    [$._form_after_word_closed, $._form_after_word_open],
    [$._form_after_operand_closed, $._form_after_operand_open],
    [$._form_after_block_closed, $._form_after_block_open],
    [$._operand, $.word],
    [$._annotation, $.marked_block],
  ],

  rules: {
    source_file: ($) =>
      seq(optional(seq($.scope_line, repeat(alias($._scope_mark, $.mark)))), repeat($.const_declaration)),

    comment: (_) => token(prec(1, seq("//", /[^\n]*/))),
    doc_comment: (_) => token(prec(2, seq("///", /[^\n]*/))),
    file_comment: (_) => token(prec(2, seq("//!", /[^\n]*/))),

    // ------------------------------------------------------------------------------------------------ declarations

    scope_line: ($) =>
      seq("scope", field("name", $.identifier), optional(field("parameters", $.parameters)), repeat($._clause), ";"),

    const_declaration: ($) =>
      seq(
        repeat($._annotation),
        optional("pub"),
        "const",
        field("name", $._operand),
        $._binding,
        repeat($._clause),
        ";",
      ),

    let_declaration: ($) =>
      seq(
        "let",
        optional("mut"),
        field("pattern", $._operand),
        $._binding,
        repeat($._clause),
        optional(seq("else", field("else", $.block))),
        ";",
      ),

    _binding: ($) =>
      choice(
        seq(":=", field("value", $._value)),
        seq(":", field("type", $._type), optional(seq("=", field("value", $._value)))),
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
        optional(field("arguments", alias($._arguments_immediate, $.arguments))),
      ),

    tag: ($) => seq("#", field("value", $._operand)),

    _clause: ($) => choice($.requires_clause, $.limit_clause),

    requires_clause: ($) => seq("requires", field("condition", $._requirement_value)),

    limit_clause: ($) => seq("limit", $.limit_entry, repeat(seq("and", $.limit_entry))),

    limit_entry: ($) => prec.right(seq(field("kind", $.identifier), optional(field("bound", $._operand)))),

    type_requirement: ($) => seq(field("type", $._operand), ":", field("shape", $._operand)),

    // ----------------------------------------------------------------------------------------------------- types

    struct_type: ($) =>
      seq(
        "struct",
        optional(field("parameters", alias($._parameters_immediate, $.parameters))),
        "{",
        repeat($.field_declaration),
        "}",
      ),

    field_declaration: ($) =>
      seq(
        repeat($._annotation),
        field("name", $.identifier),
        ":",
        field("type", $._type),
        optional(seq("=", field("default", $._value))),
        ";",
      ),

    union_type: ($) =>
      seq(
        "union",
        optional(field("parameters", alias($._parameters_immediate, $.parameters))),
        optional(field("tag", $.identifier)),
        "{",
        repeat($.variant_declaration),
        "}",
      ),

    variant_declaration: ($) =>
      seq(repeat($._annotation), field("name", $.identifier), optional(seq(":", field("payload", $._type))), ";"),

    enum_type: ($) =>
      seq("enum", optional("open"), optional(field("backing", $.identifier)), "{", repeat($.enumerator), "}"),

    enumerator: ($) =>
      seq(repeat($._annotation), field("name", $.identifier), optional(seq("=", field("value", $._value))), ";"),

    distinct_type: ($) =>
      seq(
        "distinct",
        optional(field("parameters", alias($._parameters_immediate, $.parameters))),
        field("base", $._operand),
      ),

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
              seq($._function_result, repeat($._clause), optional(field("body", $.block))),
              seq(repeat1($._clause), optional(field("body", $.block))),
              field("body", $.block),
              field("body", $._chain_or_operand),
            ),
          ),
        ),
      ),

    _function_result: ($) =>
      seq("->", optional(seq(field("result_name", $.identifier), ":")), field("result", $._chain_or_operand)),

    parameters: ($) => seq("(", optional(commaSeparated($.parameter)), ")"),

    /** A type constructor's parameters touch its keyword, `struct(T: type)`, so `distinct (A, B)` keeps a tuple. */
    _parameters_immediate: ($) => seq(token.immediate("("), optional(commaSeparated($.parameter)), ")"),

    parameter: ($) =>
      seq(
        repeat($.mark),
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
          $.quote_expression,
          $.marked_block,
        ),
      ),

    expression_statement: ($) =>
      seq(
        choice(
          $._chain_or_operand,
          alias($._user_form_open, $.form),
          alias($._reserved_form_open, $.form),
          $.function_literal,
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

    defer_statement: ($) =>
      seq(
        "defer",
        optional(field("condition", alias($._arguments_immediate, $.arguments))),
        field("statement", $._statement),
      ),

    marked_block: ($) => seq(repeat1($.mark), field("body", $.block)),

    // ----------------------------------------------------------------------------------------- core expressions

    switch_expression: ($) =>
      seq("switch", field("value", $._form_value), "{", repeat($.case_arm), "}"),

    case_arm: ($) =>
      seq(
        "case",
        field("pattern", $._pattern),
        repeat(seq(",", field("pattern", $._pattern))),
        optional(seq("if", field("guard", $._form_value))),
        field("body", $.block),
      ),

    _pattern: ($) => choice($._operand, alias($._form_chain, $.operator_chain)),

    loop_expression: ($) => seq("loop", optional($.label), optional($.limit_clause), field("body", $.block)),

    labeled_block: ($) => seq("block", $.label, field("body", $.block)),

    label: ($) => seq(token.immediate(":"), field("name", alias(token.immediate(IDENTIFIER), $.identifier))),

    capture_block: ($) => seq(field("captures", $.captures), field("body", $.block)),

    asm_expression: ($) =>
      seq(
        "asm",
        field("arguments", $.arguments),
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

    quote_expression: ($) => seq("quote", field("body", $.block)),

    // ------------------------------------------------------------------------------------------------------ forms

    // A form opens at a leading word; inside it a name where the expression cannot go on is a word, a `{` a block,
    // and after a block a name continues the form only on the line of the closing `}`, R-270. Inside a form only
    // `if`, `for`, `while`, `unroll` and `tail` open a nested form, and `switch` and `loop` nest as themselves. A form
    // that ends in a block closes its statement, R-027, so each form has a closed and an open variant.
    _user_form_closed: ($) => prec(-1, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_closed)),
    _user_form_open: ($) => prec(-1, seq(field("leading", alias($.identifier, $.word)), $._form_after_word_open)),
    _reserved_form_closed: ($) =>
      seq(field("leading", choice(...LEADING_FORM_WORDS)), optional($.label), $._form_after_word_closed),
    _reserved_form_open: ($) =>
      seq(field("leading", choice(...LEADING_FORM_WORDS)), optional($.label), $._form_after_word_open),
    _nested_form_closed: ($) =>
      seq(field("leading", choice(...NESTED_FORM_WORDS)), optional($.label), $._form_after_word_closed),
    _nested_form_open: ($) =>
      seq(field("leading", choice(...NESTED_FORM_WORDS)), optional($.label), $._form_after_word_open),

    _form_after_word_closed: ($) =>
      choice(
        prec.dynamic(1, seq(field("operand", $._form_operand), $._form_after_operand_closed)),
        field("operand", choice(alias($._nested_form_closed, $.form), $.switch_expression, $.loop_expression)),
        seq($.word, $._form_after_word_closed),
        seq($.limit_clause, $._form_after_operand_closed),
        seq(field("block", $.block), optional($._form_after_block_closed)),
      ),
    _form_after_operand_closed: ($) =>
      choice(
        seq($.word, $._form_after_word_closed),
        seq($.limit_clause, $._form_after_operand_closed),
        seq(field("block", $.block), optional($._form_after_block_closed)),
      ),
    _form_after_block_closed: ($) => seq(alias($._word_after_block, $.word), $._form_after_word_closed),

    _form_after_word_open: ($) =>
      choice(
        prec.dynamic(1, seq(field("operand", $._form_operand), optional($._form_after_operand_open))),
        field("operand", alias($._nested_form_open, $.form)),
        seq($.word, optional($._form_after_word_open)),
        seq($.limit_clause, optional($._form_after_operand_open)),
        seq(field("block", $.block), $._form_after_block_open),
      ),
    _form_after_operand_open: ($) =>
      choice(
        seq($.word, optional($._form_after_word_open)),
        seq($.limit_clause, optional($._form_after_operand_open)),
        seq(field("block", $.block), $._form_after_block_open),
      ),
    _form_after_block_open: ($) => seq(alias($._word_after_block, $.word), optional($._form_after_word_open)),

    /**
     * A form's operand: an expression whose `{` at depth zero ends it. Only a reserved leading word nests a form, which
     * then takes the rest of the outer one, so `else if` nests.
     */
    _form_operand: ($) => choice($._form_value, alias($._form_assignment, $.assignment)),

    /** `=` inside a form operand, `with context.clock = &mut simulated {`, R-269. */
    _form_assignment: ($) =>
      seq(
        field("left", choice($._operand, alias($._form_chain, $.operator_chain))),
        field("operator", "="),
        field("right", choice($._operand, alias($._form_chain, $.operator_chain))),
      ),

    /** A form's word: a name, or `else` and `in`, the reserved words `std/core`'s forms use as words, R-270. */
    word: ($) => choice($.identifier, "else", "in"),

    /** The name after a block, on the closing `}`'s line: its leading spaces are part of the token. */
    _word_after_block: (_) => token.immediate(prec(1, /[ \t]*[A-Za-z_][A-Za-z0-9_]*/)),

    /** `let pattern := value` inside a form or a guard, the value ending at a top-level `and`, R-276. */
    let_condition: ($) =>
      prec.right(
        seq(
          "let",
          field("pattern", $._operand),
          ":=",
          field("value", choice($._operand, alias($._let_chain, $.operator_chain))),
        ),
      ),

    // ------------------------------------------------------------------------------------------- flat chains

    _value: ($) =>
      choice(
        $._chain_or_operand,
        alias($._user_form_closed, $.form),
        alias($._user_form_open, $.form),
        alias($._reserved_form_closed, $.form),
        alias($._reserved_form_open, $.form),
        $.switch_expression,
        $.loop_expression,
        $.labeled_block,
        $.block,
        $.capture_block,
        $.asm_expression,
        $.quote_expression,
        $.function_literal,
        $.marked_block,
      ),

    _type: ($) => choice($._chain_or_operand, $.function_literal),

    _chain_or_operand: ($) => choice($._operand, $.operator_chain),

    _form_value: ($) => choice($._operand, $.let_condition, alias($._form_chain, $.operator_chain)),

    _requirement_value: ($) => choice($._operand, $.type_requirement, alias($._requirement_chain, $.operator_chain)),

    ...chainRules("operator_chain", ($) => $._operand, ($) => $._chain_operator),
    ...chainRules("_form_chain", ($) => choice($._operand, $.let_condition), ($) => $._form_chain_operator),
    ...chainRules("_let_chain", ($) => $._operand, ($) => $._let_chain_operator),
    ...chainRules("_requirement_chain", ($) => choice($._operand, $.type_requirement), ($) => $._chain_operator),

    _chain_operator: ($) =>
      choice($.operator, seq($.operator, "mut"), alias(choice("and", "or", "not", "is", "in"), $.word_operator)),
    _form_chain_operator: ($) =>
      choice($.operator, seq($.operator, "mut"), alias(choice("and", "or", "not", "is"), $.word_operator)),
    _let_chain_operator: ($) => choice($.operator, seq($.operator, "mut"), alias(choice("not", "is"), $.word_operator)),

    operator: (_) => OPERATOR,

    // ------------------------------------------------------------------------------------------------- operands

    _operand: ($) =>
      choice(
        $.identifier,
        $.dollar_identifier,
        $.number,
        $.string,
        $.prefixed_literal,
        $.character,
        $.boolean,
        $.implicit_member,
        $.struct_literal,
        $.parenthesized_expression,
        $.tuple_expression,
        $.struct_type,
        $.union_type,
        $.enum_type,
        $.distinct_type,
        $.scope_literal,
        $.import_expression,
        $.scope_type,
        $.call_expression,
        $.index_expression,
        $.member_expression,
        $.attached_operator,
        $.typed_literal,
      ),

    call_expression: ($) => prec(2, seq(field("function", $._operand), field("arguments", $.arguments))),

    arguments: ($) => seq("(", optional(commaSeparated($._value)), ")"),

    _arguments_immediate: ($) => seq(token.immediate("("), optional(commaSeparated($._value)), ")"),

    index_expression: ($) =>
      prec(2, seq(field("target", $._operand), token.immediate("["), optional(field("index", $._value)), "]")),

    member_expression: ($) =>
      prec(
        2,
        seq(
          field("target", $._operand),
          token.immediate("."),
          field("field", choice($._member_name, alias(token.immediate(/[0-9]+/), $.number))),
        ),
      ),

    attached_operator: ($) =>
      prec(2, seq(field("target", $._operand), token.immediate("."), field("operator", $.parenthesized_expression))),

    typed_literal: ($) =>
      prec(
        2,
        seq(field("type", $._operand), token.immediate("."), "{", optional(commaSeparated($._literal_item)), "}"),
      ),

    struct_literal: ($) => seq(".", "{", optional(commaSeparated($._literal_item)), "}"),

    _literal_item: ($) => choice($.field_initializer, $._value),

    field_initializer: ($) =>
      seq(field("name", choice($.identifier, $.implicit_member)), "=", field("value", $._value)),

    implicit_member: ($) => seq(".", field("name", $._member_name)),

    /** A name after `.`, where any word is a field name, keywords included, R-257. */
    _member_name: ($) => reserved("member", $.identifier),

    parenthesized_expression: ($) => seq("(", choice($._value, alias($._inline_assignment, $.assignment)), ")"),

    tuple_expression: ($) =>
      seq("(", $._tuple_item, ",", optional(seq($._tuple_item, repeat(seq(",", $._tuple_item)), optional(","))), ")"),

    _tuple_item: ($) => choice($._value, $.tuple_field),

    tuple_field: ($) => seq(field("name", $.identifier), ":", field("type", $._type)),

    dollar_identifier: ($) => seq("$", field("name", alias(token.immediate(IDENTIFIER), $.identifier))),

    boolean: (_) => choice("true", "false"),

    // ------------------------------------------------------------------------------------------------- literals

    identifier: (_) => IDENTIFIER,

    number: (_) => token(NUMBER),

    character: (_) => token(seq("'", repeat(choice(/[^'\\\n]/, /\\[^\n]/)), "'")),

    string: ($) =>
      seq('"', repeat(choice(token.immediate(prec(1, /[^"\\]+/)), $.escape_sequence)), token.immediate('"')),

    escape_sequence: (_) => token.immediate(choice(/\\u\{[^}"\n]*\}/, /\\[^u]/, /\\u/)),

    // R-195: a raw text whose one escape is `\"`, holes `{expr}` and `{{` a literal brace; a hole's own braces nest.
    prefixed_literal: ($) =>
      seq(
        field("prefix", $.identifier),
        token.immediate('"'),
        repeat(choice($.literal_text, $.hole)),
        optional(alias($._hole_unclosed, $.hole)),
        token.immediate('"'),
      ),

    literal_text: (_) => token.immediate(prec(1, /(?:[^"\\{]|\\"|\\|\{\{)+/)),

    hole: ($) => seq(token.immediate("{"), repeat($._hole_piece), token.immediate("}")),

    /** A hole the literal's closing `"` cuts short, as the lexer's token does; the literal's macro reports it. */
    _hole_unclosed: ($) => seq(token.immediate("{"), repeat($._hole_piece)),

    _hole_piece: ($) => choice(token.immediate(/(?:[^{}"\\]|\\"|\\)+/), $._hole_braces),

    _hole_braces: ($) => seq(token.immediate("{"), repeat($._hole_piece), token.immediate("}")),
  },
});

/** `rule` one or more times, separated by commas, a trailing comma allowed. */
function commaSeparated(rule) {
  return seq(rule, repeat(seq(",", rule)), optional(","));
}

/**
 * One flat chain of operands and operators, R-269: no two operands touch, and operators may stand alone, `[..]`.
 * The tail rules recurse to the right, so the chain's node holds every operand and operator as direct children.
 */
function chainRules(name, operand, operator) {
  const hidden = name.startsWith("_") ? name : `_${name}`;
  const afterOperand = `${hidden}_after_operand`;
  const afterOperator = `${hidden}_after_operator`;
  return {
    [name]: ($) =>
      prec.right(choice(seq(operand($), $[afterOperand]), seq(operator($), optional($[afterOperator])))),
    [afterOperand]: ($) => prec.right(seq(operator($), optional($[afterOperator]))),
    [afterOperator]: ($) =>
      prec.right(
        choice(seq(operator($), optional($[afterOperator])), seq(operand($), optional($[afterOperand]))),
      ),
  };
}
