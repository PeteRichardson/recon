# About guided tours

A *tour* is a walkthrough of recon that recon runs itself. The tour acts out
one step at a time, then the screen freezes and waits for your key. You can
look at any act for any time. You are never asked to guess what happened
between two captions.

A tour carries its own sample log and its own [filters][filter]. A tour
never reads your `config.toml` or your `filters.toml`. So a tour shows the
same thing on every machine.

## Starting a tour

`--list-demos` names the tours that this build ships:

```
recon --list-demos
```

`--demo` runs one of them. This is the first tour:

```
recon --demo filter-stack
```

A tour does not need a file argument, and it refuses the flags that would
fight its own data, such as `--set` and `--filter-path`.

## The controls

While a tour runs, these keys are the tour controls:

| Key | Action |
| --- | --- |
| `Enter`, `space`, `l`, `Right` | the next act |
| `h`, `Left` | the act before, rebuilt by replay |
| `q` | leave the tour and quit, emitting nothing |

While an act is still running, any key skips to the end of that act. Going
back is not a snapshot: recon clears the tour state and replays the acts
before the one you asked for, so the picture always matches the script.

Some acts ask *you* to type. The status line says what to type, and the act
finishes when the effect holds. A wrong guess changes nothing, because you
are driving the real app. The next key runs the act for you instead, so an
act you type is never a dead end.

## The tours

These are the tours that this build ships, with the summary each one prints:

| Tour | Summary |
| --- | --- |
| `filter-stack` | Exclude the noise, include what matters, toggle a row, and `!` brings them all back. |
| `hide-mode` | Hide the unmatched lines; the gutter keeps the file's own numbers. |
| `search-promote` | Search the lines, step between the hits, and turn one into a filter. |

The GIFs in this guide show the same ground as the tours. The GIF runs at a
fixed rate. The tour waits for you, and lets you step back.

{{#include glossary-links.md}}