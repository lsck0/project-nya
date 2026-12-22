["scope" "pub" "fn" "return" "let" "mut" "const" "struct"] @keyword

(comment) @comment
(documentation) @comment.documentation
(module_documentation) @comment.documentation

(string) @string
(escape_sequence) @string.escape
(integer) @number

(type_identifier) @type
(attribute "@" @attribute name: (identifier) @attribute)

(function_declaration name: (identifier) @function)
(constant_declaration name: (identifier) @constant)
(type_declaration name: (identifier) @type)
(field_declaration name: (identifier) @property)
(local_declaration name: (identifier) @variable)
(call_expression function: (identifier) @function.call)
(call_expression function: (field_expression field: (identifier) @function.call))
(parameter name: (identifier) @variable.parameter)
(field_expression field: (identifier) @property)

[":=" "->" "=" "*" "[]"] @operator
["(" ")" "{" "}"] @punctuation.bracket
["," "." ":" ";"] @punctuation.delimiter
