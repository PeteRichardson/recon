; recon's code items for Java (#776), after the grammar's own
; queries/tags.scm. Each capture but @name is the singular of a code-item
; kind; @name is the name of that code item.
;
; A package is a module, named by its last part, as the module of a
; module-info.java file is. Each type has only its own kind: an interface
; is not also a class.
(package_declaration [(identifier) (scoped_identifier)] @name) @module
(module_declaration name: (_) @name) @module
(class_declaration name: (_) @name) @class
(record_declaration name: (_) @name) @class
(interface_declaration name: (_) @name) @interface
(annotation_type_declaration name: (_) @name) @interface
(enum_declaration name: (_) @name) @enum
; Each method is in a type, so each one is a method: one with no body in an
; interface, and one in an anonymous class, which is no code item, too. An
; element of an annotation type is a method with no body.
(method_declaration name: (_) @name) @method
(constructor_declaration name: (_) @name) @method
(compact_constructor_declaration name: (_) @name) @method
(annotation_type_element_declaration name: (_) @name) @method
; A `static final` field is a constant, and so is each field of an
; interface: Java makes it `static final`. Each name of the field is a
; constant.
(field_declaration
  (modifiers "static" "final")
  declarator: (variable_declarator name: (_) @name) @constant)
(field_declaration
  (modifiers "final" "static")
  declarator: (variable_declarator name: (_) @name) @constant)
(constant_declaration
  declarator: (variable_declarator name: (_) @name) @constant)
