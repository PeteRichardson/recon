# Panes

Panes are hidable and zoomable in-app or from the command line.
- Toggle zoom on the focused pane with `z`


## **Explorer**
- Navigate with arrows and h|j|k|l vim keys to select a file for viewing.
- Incremental search with `/`
- Highlighted lines indicate files that match an active include filter
- Coloured filetype icons beside each entry, when the terminal can draw them (`[view] icons` in config.toml, `auto` by default)
- Reveal and Focus the explorer pane with `e`. Hide it with `E`

## **File View**
- display a view of the currently selected file.
- Cycle through configured views of a file type using `-`.
- Views are configurable, and include built-in (raw, hex, image) and user supplied (via pre-processing commands in config.toml.  e.g. running json through a jq command before displaying.)
- Reveal and Focus the file view with `t`. Hide it with `T`
- In a source file, the top border shows the **code item that holds the cursor** after the path, such as `App::draw`. recon finds it in the background when the file view gets the focus. Turn it off with `[view] code_item = false`.
- A file longer than the pane has a **minimap** at the right of its text: the search hits as braille dots, the density of the filter matches as bars, and a thick rule on the rows that are on screen. Click or drag on it to go to that part of the file. Hide or show it with `M`.
- A file whose lines run past the right edge has a **horizontal scroll bar** on the row above the bottom border: a `▁` track and a `█` thumb. Click or drag it to look sideways without moving the cursor — yanks and the word under the cursor stay put; `h`, `l` or any column motion give the view back to the cursor, while `j`, `k` and the wheel keep your column. A file that fits has no bar. Turn it off with `[view] scrollbar = false`.


## **Filter Pane**
- List Filtersets and Filters.
- Enable and disable filters individually or in groups by selecting one of the Filterset's 'profiles'.
- Reveal and Focus the filter pane with `f`. Hide it with `F`


{{#include glossary-links.md}}
