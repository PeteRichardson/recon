; recon's code items for TypeScript and TSX (#776), after ecma.scm.
;
; Each type has only its own kind: an enum is not also a type.
(interface_declaration name: (_) @name) @interface
(type_alias_declaration name: (_) @name) @type
(enum_declaration name: (_) @name) @enum
(abstract_class_declaration name: (_) @name) @class
; `namespace A.B` is named `B`, and `declare module "store"` is named
; `store`. `declare global` has no module node, and is no code item.
(internal_module name: (_) @name) @module
(module name: (_) @name) @module
; A method with no body is a method in an interface or a class, but not in a
; type literal. An overload or a `declare` of a function outside a class is
; a function_signature, which is no code item.
(interface_body (method_signature name: (_) @name) @method)
; In an interface, a property with a function type is a method too.
(interface_body
  (property_signature
    name: (_) @name
    type: (type_annotation (function_type))) @method)
(class_body (method_signature name: (_) @name) @method)
(class_body (abstract_method_signature name: (_) @name) @method)
(class_body
  (public_field_definition
    name: (_) @name
    value: [(arrow_function) (function_expression) (generator_function)]) @method)
; A `const` with one name and a value at the top of a namespace or a module
; is a constant, as one at file level is.
(internal_module
  body: (statement_block
    (lexical_declaration
      kind: "const"
      (variable_declarator name: (identifier) @name value: (_)) @constant)))
(internal_module
  body: (statement_block
    (export_statement
      declaration: (lexical_declaration
        kind: "const"
        (variable_declarator name: (identifier) @name value: (_)) @constant))))
(module
  body: (statement_block
    (lexical_declaration
      kind: "const"
      (variable_declarator name: (identifier) @name value: (_)) @constant)))
(module
  body: (statement_block
    (export_statement
      declaration: (lexical_declaration
        kind: "const"
        (variable_declarator name: (identifier) @name value: (_)) @constant))))
