; recon's code items for Rust (#773), after the grammar's own
; queries/tags.scm. Each capture but @name is the singular of a code-item
; kind; @name is the name of that code item. A function in an impl or a
; trait is a method by where it is, not by this query.
(function_item name: (_) @name) @function
(trait_item body: (declaration_list (function_signature_item name: (_) @name) @function))
(struct_item name: (_) @name) @struct
(union_item name: (_) @name) @struct
(enum_item name: (_) @name) @enum
(trait_item name: (_) @name) @interface
(impl_item type: (_) @name) @impl
(type_item name: (_) @name) @type
(mod_item name: (_) @name) @module
(const_item name: (_) @name) @constant
(static_item name: (_) @name) @constant
(macro_definition name: (_) @name) @macro
