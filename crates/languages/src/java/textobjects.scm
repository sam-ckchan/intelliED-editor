(method_declaration
  body: (block
    "{"
    (_)* @function.inside
    "}")) @function.around

(constructor_declaration
  body: (constructor_body
    "{"
    (_)* @function.inside
    "}")) @function.around

(class_declaration
  body: (class_body
    "{"
    (_)* @class.inside
    "}")) @class.around

(interface_declaration
  body: (interface_body
    "{"
    (_)* @class.inside
    "}")) @class.around

(enum_declaration) @class.around

(record_declaration) @class.around

[
  (line_comment)
  (block_comment)
]+ @comment.around
