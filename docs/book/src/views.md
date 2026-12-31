# About views

recon started as a log viewer, but not every file is a log. A JSON file is
easier to read after `jq`. A photo has its data in EXIF fields. A PDF is not
text. *Views* let recon show each file in the form that makes it readable.

## The view cycle

A *view* is one way to show a file. The built-in views are:

| View | Shows |
| --- | --- |
| `raw` | the text of the file |
| `table` | a CSV file as aligned columns |
| `hex` | a hex dump |
| `image` | the file as a picture |
| `quicklook` | on macOS, a Quick Look preview |

Each file type has a *view cycle*: an ordered list of views. The first view
is the default, and `-` goes to the next view. A text file starts in `raw`, a
binary file in `hex`, and a picture in `image`. A `[[filetype]]` row in the
configuration sets the cycle for a file type.

`:view hex` in the [command palette](palette.md) chooses a view by its name.
A view of the cycle is the same as some presses of `-`: it holds for every
file of that type. You can also choose a view that is not in the cycle, for
example a command view to try before a `[[filetype]]` row names it. That
view shows only the open file. When you open another file, or push `-`, the
cycle's view comes back.

## Files with no type in their name

recon finds the type of a file from its name and its first bytes. The input
on stdin has no name, and some files have a name that does not give the type.
`--type` gives it:

```sh
curl -s https://example.com/api | recon --type json -
recon --type csv export.tmp
```

The value is an extension, or a MIME type if it contains a `/`. recon then
uses the view cycle, the colours and the code filters of that type. An
extension matches a `[[filetype]]` row by its `glob` or its `mime`; a MIME
type matches only by `mime`. `--type` is for one file, or for `-`.

While stdin is open, a command view shows its output for the part that has
come. When stdin closes, recon runs the view again on all of it.

## Command views

A *command view* shows a file as the output of a program that you name in
the configuration:

```toml
[commands]
jq   = ["jq", "."]
exif = ["exiftool", "{file}"]

[[filetype]]
glob  = "*.json"
views = ["jq", "raw", "hex"]
```

The program is yours, not part of recon. Thus a command view makes recon
extensible without a plugin system: each program that writes text, or a
picture, can become a view. A command that writes CSV can line its columns
up too, with `align = true` beside `output = "text/csv"`.

A command can write more output than fits in memory, or run for a long
time. Past 10 MiB, or with `spool = true`, recon writes the output to a
spool file and shows the lines while the command runs, as for a file that
grows. `Ctrl-c` stops the command and keeps its lines.

A [set file on the config path](filter-sets.md#sets-for-a-team) can have
these tables too. Its views go after the views of your own row, and before
`raw` and `hex`. Name one as `pack:view` in your row to put it first.

## Aligned columns

`table` reads a CSV file with the real CSV grammar — quotes, commas inside
fields, new lines inside quoted fields — and shows one aligned line per
record, `xsv table` style. No borders and no wrapped cells, so filters and
search work on the rows like on any other view. It is opt-in:

```toml
[[filetype]]
glob  = "*.{csv,tsv}"
views = ["table", "raw"]
```

## Filters operate on the view

The most important rule is that **filters and search operate on the lines of
the view, not on the bytes on disk**. A filter on a JSON key matches the one
line where `jq` puts that key. A filter on an EXIF field matches a field that
only `exiftool` can show. For the decision, see
[ADR 0006](https://github.com/PeteRichardson/recon/blob/main/docs/adr/0006-filters-run-on-the-view.md).

![A JSON file in its jq view, a filter on the jq lines, and the raw view](images/command-view.gif)

A picture has no lines, so you cannot filter or search it.

## Pictures and previews

The `image` view fills the pane with the picture. recon asks the terminal at
startup how it draws pictures. kitty and Ghostty use the kitty protocol,
iTerm2 uses its own protocol, and other terminals can use sixel. All other
terminals, and recon in tmux, show the picture as half-block characters.

On macOS, the `quicklook` view shows previews of files that a terminal cannot
otherwise show, such as PDFs, Photoshop files, Keynote and Pages documents,
camera RAW files and videos. Thus recon is also a general file browser.

## Syntax color

In a text view, recon colors keywords, strings and comments in approximately
150 languages. By default it uses the palette of your terminal, so it agrees
with your theme. `--theme` selects a bundled theme or a `.tmTheme` file.
Syntax color is a layer on a view, not a view of its own, and filter colors
stay on top of it.
