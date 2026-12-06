; Darcula colours Java by role, not by every identifier: declarations of methods (yellow),
; fields and constants (purple), enum constants (purple italic), annotations, keywords and
; primitive types (orange). Calls, locals, parameters and type uses stay plain text.
; Later patterns win over earlier ones.

(type_identifier) @type

[
  (boolean_type)
  (integral_type)
  (floating_point_type)
  (void_type)
] @type.builtin

(method_declaration
  name: (identifier) @function)

; Fields: declared names, and `this.x` / `Type.x` accesses.
(field_declaration
  declarator: (variable_declarator
    name: (identifier) @property))
(field_access
  field: (identifier) @property)

((identifier) @constant
  (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))

(enum_constant
  name: (identifier) @variant)

(annotation
  "@" @attribute
  name: (_) @attribute)
(marker_annotation
  "@" @attribute
  name: (_) @attribute)

[
  (hex_integer_literal)
  (decimal_integer_literal)
  (octal_integer_literal)
  (binary_integer_literal)
  (decimal_floating_point_literal)
  (hex_floating_point_literal)
] @number

[
  (character_literal)
  (string_literal)
] @string

(escape_sequence) @string.escape

[
  (true)
  (false)
  (null_literal)
  (this)
  (super)
] @keyword

[
  (line_comment)
  (block_comment)
] @comment

((block_comment) @comment.doc
  (#match? @comment.doc "^/\\*\\*"))

[
  "abstract"
  "assert"
  "break"
  "case"
  "catch"
  "class"
  "continue"
  "default"
  "do"
  "else"
  "enum"
  "exports"
  "extends"
  "final"
  "finally"
  "for"
  "if"
  "implements"
  "import"
  "instanceof"
  "interface"
  "module"
  "native"
  "new"
  "non-sealed"
  "open"
  "opens"
  "package"
  "permits"
  "private"
  "protected"
  "provides"
  "public"
  "requires"
  "record"
  "return"
  "sealed"
  "static"
  "strictfp"
  "switch"
  "synchronized"
  "throw"
  "throws"
  "to"
  "transient"
  "transitive"
  "try"
  "uses"
  "volatile"
  "when"
  "while"
  "with"
  "yield"
] @keyword
