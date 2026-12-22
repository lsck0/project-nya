; The text objects of R-402: each match captures an `.outer` and its `.inner`, the inside of braces by `#offset!`.

(const_declaration
  value: (function_literal
    body: (block) @function.inner)
  (#offset! @function.inner 0 1 0 -1)) @function.outer

(let_declaration
  value: (function_literal
    body: (block) @function.inner)
  (#offset! @function.inner 0 1 0 -1)) @function.outer

((function_literal
  body: (block) @function.inner) @function.outer
  (#offset! @function.inner 0 1 0 -1))

((block) @block.outer @block.inner
  (#offset! @block.inner 0 1 0 -1))
