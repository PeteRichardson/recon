; recon's code items for C (#774), after the grammar's own queries/tags.scm.
; The C++ query starts with this file. Each capture but @name is the
; singular of a code-item kind; @name is the name of that code item.
;
; Only a definition is a code item: a prototype with no body is not, and a
; struct, union or enum is one only with its body.
(function_definition declarator: (_) @name) @function
(struct_specifier name: (_) @name body: (_)) @struct
(union_specifier name: (_) @name body: (_)) @struct
(enum_specifier name: (_) @name body: (_)) @enum
; One with a body but no name, as in `typedef struct {…} Point;`, is a code
; item with no name.
(struct_specifier !name body: (_)) @struct
(union_specifier !name body: (_)) @struct
(enum_specifier !name body: (_)) @enum
; Each name a typedef gives is a type of its own.
(type_definition declarator: (_) @name @type)
; A function-like #define is a macro, not a function.
(preproc_def name: (_) @name) @macro
(preproc_function_def name: (_) @name) @macro
; A const or constexpr with a value is a constant, one for each name it
; gives. One in a function body is local: the code drops it.
((declaration
  (type_qualifier) @_const
  declarator: (init_declarator declarator: (_) @name) @constant)
 (#any-of? @_const "const" "constexpr"))
