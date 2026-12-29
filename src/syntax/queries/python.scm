; recon's code items for Python (#775), after the grammar's own
; queries/tags.scm. Each capture but @name is the singular of a code-item
; kind; @name is the name of that code item.
;
; A def is a function; the code makes one in a class a method. A decorated
; def or class starts on its own line, not on the line of the decorator.
(function_definition name: (_) @name) @function
(class_definition name: (_) @name) @class
; A lambda with a name is a def written short, at any level.
(expression_statement
  (assignment left: (identifier) @name right: (lambda)) @function)
; An assignment to one name at module level is a constant. One with no
; value, `x: int`, gives no constant, and one to more than one name,
; `a, b = …`, or to an attribute or an item is not a constant.
((module
  (expression_statement
    (assignment left: (identifier) @name right: (_) @_value) @constant))
 (#not-match? @_value "^lambda\\b"))
