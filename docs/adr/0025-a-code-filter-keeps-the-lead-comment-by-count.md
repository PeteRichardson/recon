# ADR 0025: a code filter keeps the lead comment of a code item, by count

**Status:** accepted
**Date:** 2026-12-29

## Context

A code filter shows the start and end lines of each code item, as an
outline (#610). The comment above a function or a type often says what it
does, and the outline did not show it (#783). Tree-sitter gives comments as
nodes of the syntax tree (ADR 0024), so recon can find the comment that
belongs to an item without a guess from the text.

## Decision

- **The lead comment** of a code item is the comment-only and
  attribute-only lines directly above it. A blank line or a line with code
  stops it. In a language with no tree-sitter grammar, the syntect scan
  finds it (#789): a line is a comment line when each token that is not
  white space has a `comment` scope. That scan does not find attributes,
  so there an attribute line is a code line and stops the lead.
- **A Python docstring is part of the lead** (#788), although it is under
  the `def` or `class` line: the string that is the first statement of the
  body. It gets a full count of its own, beside the `#` comment above. A
  line with only the opening quotes does not count, and the closing one
  shows only at `all`.
- **A count says how much a code filter keeps:** `comment_lines` 0 (the
  default) keeps none, N keeps the first N comment lines, and `all` (or -1)
  keeps the whole lead comment and its attribute lines. A count never keeps
  an attribute line.
- **Lead comment lines are neighbor lines** (ADR 0016), as end lines are:
  `n` and `N` step over them, an exclude filter removes them, and
  `--no-neighbors` leaves them out.
- **One value, three places:** `[view] comment_lines`, `--comment-lines`
  (which wins), and `:comments <n>|all` for the session. The actions
  `global.comments.more`, `.less` and `.toggle` step it. `all` is off the
  scale: `more` at `all` does nothing, `less` from `all` goes to the last
  count, and the toggle from 0 goes back to the last value, 1 at first.
- **The actions have no default key.** recon has few free keys, so the
  keymap now has actions with no default key: a `[keymap]` line binds them,
  and the palette runs them by name. Their names follow ADR 0011, not the
  `comments-more` names that #783 first gave.

## Consequences

- The outline can show what each item is for, at the cost the user
  chooses, from one line to the whole comment.
- A lead comment line can sit in an earlier block of a block pass than its
  item, so a pass grows the visible lines from the first row it marked.
- `--print-keymap` lists the actions with no key, with an empty list.
