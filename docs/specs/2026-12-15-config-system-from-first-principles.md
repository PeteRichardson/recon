# Config system from first principles (draft)

**Status:** brainstorm, not decided
**Date:** 2026-12-15
**Related:** #731, goal #732, ADR 0018, 0019, 0021, 0023

The grilling for #731 became too complex. This draft starts again from the
requirements and the use cases. It does not use the current implementation,
or the plan of the goal "Single config path", as a base.

## Base requirements (owner)

- recon config files are `.toml` files.
- There can be zero, one, or more config files.
- All config files are parsed with the same schema.
  - There is no difference between a config file and a filter set file.
  - No key is required, because a required key breaks the "zero config
    files" case.
- Each necessary value has a sensible default. A default can depend on the
  OS.
- recon finds config files with a simple mechanism. A Unix-idiomatic
  mechanism is preferred: for example, a PATH of directories and a naming
  convention for the config files in a directory (possibly a configurable
  regex or glob).

## Use cases that recon must support (owner)

The file names below are examples only. They are not requirements.

- **New install, no config file.** The user has just compiled, copied or
  installed recon into their PATH. recon runs with sensible defaults, for
  example for the log file location and the available filter sets (only the
  built-in sets).
- **Light customization.** One config file with the user's changes. Any key
  or table is permitted. recon finds and handles overrides, duplicate
  entries and other possible errors.
- **Organization in more than one file.** When the single file becomes
  large, the user can move groups of entries into other config files.
  - Support for one file type: a `pdf.toml` that holds the commands,
    filetypes, aliases, keymaps, filter sets, profiles and filters for PDF
    files. Or all the entries for `.mcap` files.
  - A `team.toml` that a team makes and maintains. It can be in a shared
    folder or a team repository.
  - A `project.toml` with entries for the local project only. Possible
    future entries such as `[ignore]` or `[lazy]` can go here: they tell
    recon which folders of the project it must not descend into or parse
    before they are needed.
  - Load-on-demand files for filters that the user needs only sometimes.
    For example, a folder of files that identify specific bugs: if a log
    possibly shows bug 57, the user loads `bugfilters/bug57.toml` to
    identify or confirm it.
- **Actions that config files make possible.**
  - Override: change the view list for a file type.
  - Add: add a folder of more filter sets; add support for `.mcap` files.
  - Remove or hide: remove, hide or unlist the built-in `code` filters,
    which the user never uses.

## Requirements to add (proposed)

1. **Precedence that the user can predict.** When two files set the same
   key, one rule says which file wins. The user can read the rule from the
   file order, not from the file names. The Unix model is "first on the
   PATH wins".
2. **The user's own file always wins.** The user can change a value from a
   team or shared file without an edit to that file. A shared file is often
   read-only, or `git pull` overwrites it.
3. **Removal without an edit.** The user can hide one set, one command, or
   one complete file that a shared file gives.
4. **Provenance.** For each value in force, recon can show the file that
   set it and the file that it replaced.
5. **Isolated run.** The user can run recon with exactly one named file, or
   with no file, for a test, a bug report or a demo (#691).
6. **recon writes config.** `S` saves a set from the UI. recon must know
   which file it writes to, and it must keep the comments and the other
   tables of that file.
7. **Errors in a file that the user does not own.** A broken team file must
   not stop the user without a clear message. Decide: refuse to start, or
   skip the file and show a warning.
8. **Trust.** A `project.toml` in a cloned repository can hold `[commands]`
   and editor templates, so it can run programs. If recon reads it only
   because the user opened a log in that folder, that is a risk. `direnv`
   and Git's `safe.directory` have the same problem, and they ask the user to
   approve a folder first.
9. **Paths in a file.** A relative path in a shared file has one meaning:
   relative to the file. The file then still works on a different machine.
10. **Start-up speed.** A shared folder can hold hundreds of files. recon
    must not parse all of them at each start.

## Conflicts to solve

- **Load-on-demand needs two states.** Some files are found but not loaded
  (for example `bugfilters/bug57.toml`), and other files are loaded. A PATH
  has only one state: on the PATH or not. A second idea is necessary, for
  example a "library" folder that the set picker can browse but that recon
  does not load at start.
- **`project.toml` is not on a fixed PATH.** Its location depends on the
  current directory or on the log file. Tools usually find this type of file
  with a search up the directory tree (Git finds `.git` this way, and editors
  find `.editorconfig` this way). This is a second discovery mechanism, not
  the PATH.
- **"Any key in any file" and "the user's file wins".** These agree only if
  the order comes from the user (the PATH order) and not from the file kind.
  (Agreed in the #731 grilling, Q2: path order for every key.)
- **"Duplicates are found and handled".** For one value, such as one keymap
  line, "first wins" is easy. For a list, such as the views of a file type,
  decide if a later file replaces the list, adds to it, or is refused. The
  case "change the view list for a file type" needs replace. The case "add
  support for `.mcap`" needs add.

## Open questions

1. **Project files.** Does recon find `project.toml` itself, with a search
   up from the current directory? Or does the user add `./project.toml` to
   the PATH? If recon finds it, is an approve step (trust) necessary?
2. **Load-on-demand.** Does the user load `bug57.toml` with a flag (for
   example `--add bug57.toml`), from the picker in the TUI, or both? Do its
   sets stay for later starts, or only for this run?
3. **Removal syntax.** One general way to hide a thing by name (for example
   `[hide] sets = ["code"]`)? Or a control per feature, as `listed = false`
   and `.ignore` are today?
4. **File naming.** Is each `*.toml` file in a PATH directory a config file?
   A glob is simple, but then no other `.toml` file can be in those
   directories.

## Decisions so far

- Every table is permitted in every file (#731 grilling, Q1).
- Precedence is the path order for every key (#731 grilling, Q2).
