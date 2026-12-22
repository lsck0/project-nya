; The injections of R-402. The grammar reads no imports, so a prefixed literal's language comes from this static list
; of prefixes; Neovim shows each only where that parser is installed. One match takes every text piece of one
; literal, its holes left out, so each literal is its own document.

((prefixed_literal
  prefix: (identifier) @injection.language
  [
    (literal_text) @injection.content
    (hole)
  ]+)
  (#any-of? @injection.language "sql" "html"))

((prefixed_literal
  prefix: (identifier) @_prefix
  [
    (literal_text) @injection.content
    (hole)
  ]+)
  (#eq? @_prefix "re")
  (#set! injection.language "regex"))

((asm_expression
  body: (block
    [
      (string) @injection.content
      (expression_statement
        (string) @injection.content)
    ]))
  (#offset! @injection.content 0 1 0 -1)
  (#set! injection.include-children)
  (#set! injection.language "asm"))
