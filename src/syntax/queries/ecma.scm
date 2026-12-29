; recon's code items for JavaScript and TypeScript (#776), after the
; grammars' own queries/tags.scm. Each capture but @name is the singular of
; a code-item kind; @name is the name of that code item. Each language adds
; its own query to this one: a pattern here can use only the nodes that the
; two grammars both have.
(function_declaration name: (_) @name) @function
(generator_function_declaration name: (_) @name) @function
(class_declaration name: (_) @name) @class
; A function value is a function at each level when it has a name: in a
; declaration, an assignment to a name or a member (named by the member),
; or a key of an object.
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression) (generator_function)]) @function
(assignment_expression
  left: [
    (identifier) @name
    (member_expression property: (_) @name)
  ]
  right: [(arrow_function) (function_expression) (generator_function)]) @function
(pair
  key: (_) @name
  value: [(arrow_function) (function_expression) (generator_function)]) @function
(object (method_definition name: (_) @name) @function)
; A function or class value with a name of its own is a code item where
; it is: returned, in an array, passed as an argument. A function value of
; a pattern above is only that function.
[
  (function_expression name: (_) @name)
  (generator_function name: (_) @name)
] @function
(class name: (_) @name) @class
; In a class each function is a method, also in a class with no name,
; which is no code item. A field with a function value is a method too,
; but each language has its own field node.
(class_body (method_definition name: (_) @name) @method)
; A default export with no name is a code item with no name.
(export_statement
  value: [(arrow_function) (function_expression) (generator_function)] @function)
(export_statement value: (class) @class)
; A `const` at file level with one name and a value is a constant. When the
; value is a function, the pattern above matches the same node, and the
; code item is only a function.
(program
  (lexical_declaration
    kind: "const"
    (variable_declarator name: (identifier) @name value: (_)) @constant))
(program
  (export_statement
    declaration: (lexical_declaration
      kind: "const"
      (variable_declarator name: (identifier) @name value: (_)) @constant)))
