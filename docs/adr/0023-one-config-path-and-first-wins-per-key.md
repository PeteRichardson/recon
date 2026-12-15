# ADR 0023: one config path, and the first file wins each key

**Status:** accepted
**Date:** 2026-12-15

## Context

recon read its configuration from two lists. `config.toml` came from the
config home, or from the one file that `-c` names (#537). The set files came
from the config home and then from the directories of `RECON_FILTER_PATH`
(#46). The two lists did not agree. `-c small.toml` replaced `config.toml`,
but recon still read every set file in the config home, so a broken
`filters.toml` stopped a run that named a small test config (#691). And a
team could share set files on the filter path, but not a `config.toml`.

## Decision

- **One config path.** `RECON_CONFIG_PATH` (or `--config-path`) is a list of
  directories and files, colon-separated as `PATH` is. A value replaces the
  default, which is the config home alone. To add to the default, the user
  names it too, as for `PATH`. `-c FILE` (or `RECON_CONFIG`) is a path of
  that one file, so recon reads no other file (#691).
- **An entry's kind comes from the disk and the name.** A directory gives
  its `config.toml`, then `filters.toml`, then each `*.filters.toml` in name
  order. A file named `filters.toml` or `*.filters.toml` is a set file. Any
  other file is a config file, whatever its name. An entry that is not there
  is a directory, which is skipped, unless its name ends in `.toml`: then it
  is a file, and a config file that is not there stops the start.
- **Every config file applies, and the first that sets a key wins it.** The
  merge is key by key inside a table: one `[keymap]` line, one `[commands]`
  name, one `[aliases]` name, one `[filter_dirs]` directory, one `[log]`
  key. `[[filetype]]` rows add up, in path order. This is the rule that
  `Config::apply` already used to put a flag above the file, so the file
  layer is the files in path order. The rules of ADR 0018 and 0021 for packs
  do not change: the config files come first, then the packs.
- **`S` saves to `filters.toml` in the first directory on the path,** which
  need not be there yet. A path with no directory has nowhere to save, and
  `S` refuses with a message.
- **`RECON_FILTER_PATH` and `--filter-path` stay,** as the old name. Their
  directories are added after the config path, and each start shows a
  warning that names the new name. A team's `.envrc` does not break.
- **A message names the file.** A `[keymap]` error names the file that holds
  the line. `--print-startup` lists each config file and each entry of the
  path, and names the file of each alias, command, row and changed key.
  `--version` reads the `[model]` table from the same path.

## Considered options

- **One config file on the path; the others ignored, or an error.** It is
  simple, but a team then cannot share a `config.toml` beside its set files,
  and a user cannot try one more command with a small file after their own.
  Rejected: the user saw no reason to have only one config file, and the
  collision rules were already there.
- **`[filter_dirs]` and `[log]` from the first config file only.** Proposed
  so that a later file could not change which set files recon reads.
  Rejected: config files are always read whole, and `[filter_dirs]` selects
  set files only, so a later file cannot change which config files apply.
  The first file still wins each directory's lists. One rule for every table
  is easier to explain.
- **Refuse `S` when the first entry is not a directory.** Rejected: a path
  such as `small.toml:~/.config/recon` has an obvious place to save.
- **Drop `RECON_FILTER_PATH`.** Rejected for now: it would break the setups
  that use it, for a small gain.

## Consequences

- With no setting, recon reads the same files in the same order as before.
- A directory of `RECON_FILTER_PATH` now gives its `config.toml` too, after
  the user's own. The user's own keys still win.
- `--config` no longer means "the config file, and the set files of the
  config home". A user who wants both puts the file on the config path
  before the config home.
- #731 (one file format for config files and set files) builds on this
  path: the merge rule is already here.
