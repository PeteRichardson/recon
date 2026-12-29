; recon's code items for Go (#775), after the grammar's own queries/tags.scm.
; Each capture but @name is the singular of a code-item kind; @name is the
; name of that code item. A `var` is no code item (#770).
(package_clause (package_identifier) @name) @module
(function_declaration name: (_) @name) @function
(method_declaration name: (_) @name) @method
; A struct or an interface type has only that kind, not also `types`: each
; other type, and an alias, is a type.
(type_spec name: (_) @name type: (struct_type)) @struct
(type_spec name: (_) @name type: (interface_type)) @interface
((type_spec name: (_) @name type: (_) @_type) @type
 (#not-match? @_type "^(struct|interface)\\b"))
(type_alias name: (_) @name) @type
; A method of an interface type has no body.
(type_spec
  type: (interface_type (method_elem name: (_) @name) @method))
; Each constant is a code item, also each one of a `const (…)` block. The
; first name of a spec makes the spec the item, so that a constant over
; more than one line has its extent; each name after it is an item too.
; A pattern with two `name:` fields does not match, but only a name is an
; identifier child of a spec: its value is an expression list.
(const_spec . name: (identifier) @name) @constant
(const_spec (identifier) (identifier) @name @constant)
