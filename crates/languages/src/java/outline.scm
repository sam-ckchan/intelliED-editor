(block_comment) @annotation

(class_declaration
  "class" @context
  name: (identifier) @name) @item

(interface_declaration
  "interface" @context
  name: (identifier) @name) @item

(enum_declaration
  "enum" @context
  name: (identifier) @name) @item

(record_declaration
  "record" @context
  name: (identifier) @name) @item

(annotation_type_declaration
  "@interface" @context
  name: (identifier) @name) @item

(method_declaration
  name: (identifier) @name
  parameters: (formal_parameters) @context) @item

(constructor_declaration
  name: (identifier) @name
  parameters: (formal_parameters) @context) @item

; A declaration may declare several fields, so @item is on each declarator.
(field_declaration
  declarator: (variable_declarator
    name: (identifier) @name) @item)

; A field of an interface.
(constant_declaration
  declarator: (variable_declarator
    name: (identifier) @name) @item)

(enum_constant
  name: (identifier) @name) @item
