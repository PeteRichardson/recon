; recon's code items for C++ (#774), after the grammar's own
; queries/tags.scm. The C query comes before this file: these patterns add
; what C++ has and C has not.
(class_specifier name: (_) @name body: (_)) @class
(class_specifier !name body: (_)) @class
(namespace_definition name: (_) @name) @module
(alias_declaration name: (_) @name) @type

; A function declared in a class, with no body there, is a method of it:
; the code makes a function a method by the class around it. A field that
; holds a function pointer has a parenthesized declarator, and is no method.
(field_declaration
  declarator: (function_declarator
    declarator: [(field_identifier) (operator_name) (destructor_name)] @name)) @function
(field_declaration
  declarator: (_
    (function_declarator
      declarator: [(field_identifier) (operator_name) (destructor_name)] @name))) @function
; A constructor, a destructor or a template member is a declaration.
(field_declaration_list
  (declaration
    declarator: (function_declarator
      declarator: [(identifier) (operator_name) (destructor_name)] @name)) @function)
(field_declaration_list
  (template_declaration
    (declaration
      declarator: (function_declarator
        declarator: [(identifier) (field_identifier) (operator_name) (destructor_name)] @name)) @function))
; A cast operator, `operator bool() const`, has no function declarator.
(field_declaration_list
  (declaration declarator: (operator_cast) @name) @function)
