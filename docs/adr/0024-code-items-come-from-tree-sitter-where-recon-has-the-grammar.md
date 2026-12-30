# ADR 0024: code items come from tree-sitter where recon has the grammar

**Status:** accepted
**Date:** 2026-12-28

## Context

Code filters, end lines, `>` / `<` reveals, `D` and the project index all
use the code items of a file: their kinds, extents and names. recon found
them in the scopes of the syntect grammar that colours the file (#610,
#736). A colour grammar is not a parser. It gives scopes line by line, and
recon made code items from them by rules: the depth of the scope stack for
an extent, a keyword fallback for Swift, indentation for Python. The rules
had faults. 54% of the Swift end lines were wrong before #758. A multi-line
Rust signature ended on its last parameter line. A Rust `const fn` was also
a constant, and `impl Widget for &mut App` gave the names `mut` and `App`.

The scan was also slow: 12 to 13 µs a line, against 2.5 µs a line for a
tree-sitter parse and query of the same files (#757). A tree-sitter grammar
gives a syntax tree, so each code item has an exact start, end and parent.

## Decision

- **Where recon has a tree-sitter grammar for the language of a file, its
  code items come from the syntax tree.** Every other language keeps the
  syntect scan. Colour stays with syntect (#759 is the backlog issue for
  colour).
- **One detection.** The syntect grammar that colours the file names its
  language, and a map from that grammar's name gives the tree-sitter
  grammar. recon does not detect the language a second time, so colour,
  code items, `D` and the index always agree on it. The `.h` rule (#768) is
  part of this one detection.
- **recon has its own query for each language,** made from the grammar's
  stock `tags.scm`. Each capture is the singular of a code-item kind, and
  `@name` is the item's name. The stock queries miss items that recon
  finds (Rust `impl`, `const` and trait method signatures, C `#define`, C++
  `namespace`, a Python `lambda` with a name, Go interface methods and type
  aliases, a Java `static final` field, a JavaScript arrow function in a
  `const`, a TypeScript `namespace` and `type`, a Swift `extension`,
  `typealias` and operator `func`) and tag some items two times. The
  stock Swift query also gives a struct, an enum and an actor the kind
  class. JavaScript and TypeScript share one query for the nodes that both
  grammars have, and each adds its own. A function is a method by
  where it is in the tree — its nearest enclosing code item is a class,
  struct, enum, impl or interface — or by a qualified name such as
  `Db::open`, not by the query.
- **The same 12 kinds on both paths** (#769). A construct gets the same
  kind in each language. The tree-sitter path drops the extra kinds that
  the syntect scopes added as a side effect, such as a Rust `const fn` that
  was also a constant. The syntect path keeps them.
- **A code item starts on the row of its name,** not on the row of an
  attribute, a decorator or a template line.
- **No fallback on a parse error.** tree-sitter recovers from errors and
  gives the items it can. A fallback would change the kinds of a whole file
  when one edit makes an error.
- **Two limits.** recon parses only a file of 10 MiB or less
  (`MAX_PREVIEW_BYTES`, the limit of the index). A larger file keeps the
  syntect scan, because a syntax tree takes 17 to 50 times the size of the
  file in memory, all at one time. As on the syntect path, a line longer
  than 10,000 bytes (`MAX_LINE_BYTES`) starts no code item: one line of
  minified code must not give thousands of functions.
- **One cargo feature, `tree-sitter`, in `default`.** It holds the runtime
  and each grammar crate. Without it, every language keeps the syntect
  scan, and CI's `--no-default-features` job tests that path.
- **The index cache format does not change.** The cache records the build,
  with its build time, so a new build reads all the files again.
- **A code item keeps its nearest parent (#796, added 2026-12-30).** The
  parent is a text with the separator of the language: `App::`,
  `<App as Widget>::`, `AppStore.`. Only the parsed languages have it, because
  the syntect scan has no tree. The index saves the parents, so this is
  format 2 of its cache.

## Considered

- **Colour from tree-sitter too.** Not now: recon's themes are TextMate
  scopes, and the captures of each grammar's `highlights.scm` differ. #759
  holds the question.
- **The stock `tags.scm` queries.** Rejected: they miss the items above,
  and recon would need rules after the query to add them back.
- **tree-sitter's own kind words** (`function`, `method`, `class`,
  `interface`, `module`, `macro`). Rejected: the 150 or so syntect
  languages need the same list as the parsed ones; a stock word has a
  different meaning in each grammar (a Rust `enum` is a `class`, a Go
  `struct` is a `type`); and the stock list has no struct, enum, impl or
  section.
- **A second detection by file extension,** as tree-sitter's own loader
  does. Rejected: two detections can disagree (`.h`), and then the colour
  and the code items of one file come from two languages.
- **A grammar for each language that syntect knows.** Rejected for the
  binary size: one grammar adds 0.2 to 8 MB. recon takes the main
  languages only (#757): Rust first, then C, C++, Python, Go, Java,
  JavaScript, TypeScript and Swift.
- **The feature off by default.** Rejected: the release binary would not
  have the parser, so the users would not get the faster and more correct
  code items.
