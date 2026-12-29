; recon's code items for JavaScript (#776), after ecma.scm.
;
; A field of a class with a function value is a method.
(class_body
  (field_definition
    property: (_) @name
    value: [(arrow_function) (function_expression) (generator_function)]) @method)
