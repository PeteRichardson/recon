; recon's code items for Swift (#777), after the grammar's own
; queries/tags.scm. Each capture but @name is the singular of a code-item
; kind; @name is the name of that code item.
;
; The grammar has one node for a class, a struct, an enum, an actor and
; an extension: its keyword says which. An extension is named by the type
; it extends.
(class_declaration declaration_kind: "class" name: (_) @name) @class
(class_declaration declaration_kind: "actor" name: (_) @name) @class
(class_declaration declaration_kind: "struct" name: (_) @name) @struct
(class_declaration declaration_kind: "enum" name: (_) @name) @enum
(class_declaration declaration_kind: "extension" name: (_) @name) @impl
(protocol_declaration name: (_) @name) @interface
(typealias_declaration name: (_) @name) @type
; A func is a function; the code makes one in a type a method. An
; operator func is named by its operator. The grammar puts the return type
; in the `name` field too, so the name is the node just after `func`.
(function_declaration "func" . name: _ @name) @function
; A func signature with no body, in a protocol, is a method.
(protocol_function_declaration "func" . name: _ @name) @method
; An init, a deinit and a subscript are methods named by their keyword.
(init_declaration name: "init" @name) @method
(deinit_declaration "deinit" @name) @method
(subscript_declaration "subscript" @name) @method
; A `let` or `var` with a closure value is a function at each level; the
; code makes one in a type a method. The closure is the code item, as the
; value of a constant is.
(property_declaration
  name: (pattern bound_identifier: (simple_identifier) @name)
  .
  (type_annotation)?
  .
  value: (lambda_literal) @function)
; A `let` at file level is a constant for each name with a value just
; after it: `let x = 1, y = 2` gives two. The value is the code item, so
; that each name has its own. A destructure, `let (a, b) = …`, has no one
; name and is not a constant. When the value is a closure, the pattern
; above matches the same node, and the code item is only a function.
(source_file
  (property_declaration
    (value_binding_pattern mutability: "let")
    name: (pattern bound_identifier: (simple_identifier) @name)
    .
    (type_annotation)?
    .
    value: (_) @constant))
