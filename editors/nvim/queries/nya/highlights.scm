; The highlight query of R-402 over the grammar of R-007. User operators, the `operator` nodes of a flat chain and the
; words of a user form, are left to the language server's semantic tokens, never captured here. Neovim lets the last
; matching pattern win, so a general pattern stands before the specific ones over the same node.

(comment) @comment
(doc_comment) @comment.documentation
(file_comment) @comment.documentation

[
  "const"
  "let"
  "mut"
  "pub"
  "struct"
  "union"
  "enum"
  "open"
  "distinct"
  "requires"
  "limit"
  "defer"
  "asm"
  "quote"
  "block"
  "case"
  "as"
  "in"
  "out"
  "inout"
  "clobber"
] @keyword

"scope" @keyword.import

"fn" @keyword.function

"return" @keyword.return

[
  "if"
  "else"
  "switch"
] @keyword.conditional

[
  "for"
  "while"
  "loop"
  "unroll"
  "break"
  "continue"
] @keyword.repeat

[
  "with"
  "tail"
] @keyword

(word_operator) @keyword.operator

; A form's reserved words are anonymous nodes the lists above capture; after a block, `} else {`, `else` is the token of
; a form's word, whose range starts at the blanks after the `}`. Every other word is a user operator's.
((word) @keyword.conditional
  (#match? @keyword.conditional "^\\s*else$"))

((word) @keyword
  (#match? @keyword "^\\s*(in|with)$"))

(limit_entry
  kind: (identifier) @keyword)

(label
  name: (identifier) @label)

(break_statement
  label: (identifier) @label)

(continue_statement
  label: (identifier) @label)

(mark
  name: (identifier) @attribute)

(tag
  "#" @attribute)

(scope_line
  name: (identifier) @module)

(const_declaration
  name: (identifier) @constant)

(const_declaration
  name: (identifier) @function
  value: (function_literal))

(const_declaration
  name: (identifier) @type.definition
  value: [
    (struct_type)
    (union_type)
    (enum_type)
    (distinct_type)
  ])

(field_declaration
  name: (identifier) @variable.member)

(variant_declaration
  name: (identifier) @constant)

(enumerator
  name: (identifier) @constant)

(field_initializer
  name: (identifier) @variable.member)

(field_rename
  name: (identifier) @variable.member)

(whole_pattern
  "@" @operator)

(member_expression
  field: (identifier) @variable.member)

(implicit_member
  name: (identifier) @constant)

(field_initializer
  name: (implicit_member
    name: (identifier) @variable.member))

(call_expression
  function: (identifier) @function.call)

(call_expression
  function: (member_expression
    field: (identifier) @function.method.call))

(parameter
  pattern: (identifier) @variable.parameter)

(capture
  name: (identifier) @variable)

(dollar_identifier) @type

(scope_type) @type.builtin

(number) @number

(boolean) @boolean

(character) @character

(string) @string

(escape_sequence) @string.escape

(prefixed_literal
  prefix: (identifier) @string.special)

(literal_text) @string

[
  ":="
  "="
  "->"
] @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ";"
  ":"
  "."
] @punctuation.delimiter

(hole
  "{" @punctuation.special
  "}" @punctuation.special)
