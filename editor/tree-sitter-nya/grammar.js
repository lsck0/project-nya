/**
 * @file tree-sitter grammar for nya lang
 * @license MIT
 */

module.exports = grammar({
  name: "nya",

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) => repeat(choice($.module_documentation, $.import, $.declaration)),

    module_documentation: (_) => token(seq("//!", /.*/)),
    documentation: (_) => token(seq("///", /.*/)),
    comment: (_) => token(seq("//", /([^/!].*)?/)),

    import: ($) => seq("const", field("name", $.identifier), ":=", "scope", field("path", $.string), ";"),

    declaration: ($) =>
      seq(
        repeat($.documentation),
        repeat($.attribute),
        optional("pub"),
        choice($.function_declaration, $.constant_declaration, $.type_declaration),
      ),

    attribute: ($) => seq("@", field("name", $.identifier), optional($.arguments)),

    function_declaration: ($) =>
      prec(
        1,
        seq(
          "const",
          field("name", $.identifier),
          choice(seq(":=", "fn", $._function_signature, field("body", $.block)), seq(":", "fn", $._function_signature)),
          ";",
        ),
      ),

    constant_declaration: ($) => seq("const", field("name", $.identifier), $._binding, ";"),

    type_declaration: ($) => seq("const", field("name", $.identifier), ":=", field("value", $.struct_type), ";"),

    struct_type: ($) => seq("struct", "{", repeat(choice($.documentation, $.field_declaration)), "}"),
    field_declaration: ($) =>
      seq(
        field("name", $.identifier),
        ":",
        field("type", $._type),
        optional(seq("=", field("default", $._expression))),
        ";",
      ),

    _binding: ($) =>
      choice(
        seq(":=", field("value", $._expression)),
        seq(":", field("type", $._type), "=", field("value", $._expression)),
      ),

    _function_signature: ($) =>
      seq("(", commaSep($.parameter), ")", optional(seq("->", field("return_type", $._type)))),

    function: ($) => seq("fn", $._function_signature, field("body", $.block)),

    parameter: ($) => seq(field("name", $.identifier), ":", field("type", $._type)),

    _type: ($) => choice($.type_identifier, $.pointer_type, $.slice_type),
    type_identifier: ($) => alias($.identifier, "type_identifier"),
    pointer_type: ($) => seq("*", $._type),
    slice_type: ($) => seq("[]", $._type),

    block: ($) => seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice($.return_statement, $.discard_statement, $.local_declaration, $.expression_statement),
    return_statement: ($) => seq("return", optional($._expression), ";"),
    discard_statement: ($) => seq("_", "=", $._expression, ";"),
    local_declaration: ($) => seq("let", optional("mut"), field("name", $.identifier), $._binding, ";"),
    expression_statement: ($) => seq($._expression, ";"),

    _expression: ($) =>
      choice($.identifier, $.integer, $.string, $.field_expression, $.call_expression, $.function),
    field_expression: ($) => seq(field("target", $._expression), ".", field("field", $.identifier)),
    call_expression: ($) => prec(1, seq(field("function", $._expression), $.arguments)),
    arguments: ($) => seq("(", commaSep($._expression), ")"),

    identifier: (_) => /[A-Za-z_][A-Za-z0-9_]*/,
    integer: (_) => /[0-9][0-9_]*/,
    string: ($) => seq('"', repeat(choice(token.immediate(prec(1, /[^"\\\n]+/)), $.escape_sequence)), '"'),
    escape_sequence: (_) => token.immediate(seq("\\", /[nt0\\"]/)),
  },
});

function commaSep(rule) {
  return optional(seq(rule, repeat(seq(",", rule)), optional(",")));
}
