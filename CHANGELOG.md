# Changelog

## v0.17.0 — 2026-12-30

This release finds code items with real parsers for nine languages, and code filters can now show the comment above each item.

### Breaking changes

- **Code filters have a new `methods` kind, and `traits` is now `interfaces`.** Before, a function in a class, a struct, an enum, an impl or an interface matched `functions`. Now it is a method, and the `D` picker shows "method" in its kind column. `functions` no longer matches these lines, so add `methods` to a profile to keep them. A profile, a `--set` item or a palette item that names `traits` is refused, and the message gives the new name, `interfaces`. ([#769](https://github.com/PeteRichardson/recon/issues/769))

### Features

- **Code items come from a real parser in Rust, C, C++, Python, Go, Java, JavaScript, TypeScript and Swift.** Before, recon found code items from the colour grammar, and it made many mistakes. For example, a C prototype was a function, a Go function with a receiver was not a method, and a Rust `impl` could get the name `mut`. Now code filters, `D` and `:index` use a syntax tree for these languages. Each item starts on the line of its name, not on its attribute or decorator, and the scan is about 5 times faster (on 119 C files, 0.51 s in place of 2.38 s). Other languages, and files larger than 10 MiB, keep the old scan. The release binary is about 17 MB larger. ([#757](https://github.com/PeteRichardson/recon/issues/757))
- **A code filter can show the comment above each code item.** Before, a code filter showed only the start and end line of each item. Now it can also keep the comment lines directly above each item: set `[view] comment_lines` or `--comment-lines` to a count (0 by default), or to `all` for the whole comment with its attribute lines. `:comments <n>|all` changes the count for the session. The actions `global.comments.more`, `global.comments.less` and `global.comments.toggle` change it too, but they have no default key: give them keys in `[keymap]`. ([#783](https://github.com/PeteRichardson/recon/issues/783))
- **In Python, the comment lines include the docstring.** With `comment_lines` set, a code filter now also shows the first lines of the docstring under each `def` or `class`. ([#788](https://github.com/PeteRichardson/recon/issues/788))
- **Comment lines work in languages that have no parser.** In the other languages, a code filter now shows the comment lines above each code item by the same `comment_lines` count. An attribute line stops the comment there. ([#789](https://github.com/PeteRichardson/recon/issues/789))

### Fixes

- **A `.h` file gets the correct language.** Before, recon read each `.h` file as Objective-C, so a C++ header had no code items and a C header had the wrong colours. Now recon reads the first 2,000 lines and chooses Objective-C, C++ or C. Colour, code items, `D` and `:index` all use this choice. ([#768](https://github.com/PeteRichardson/recon/issues/768))

## v0.16.0 — 2026-12-28

This release adds jump to definition: `D` goes to the definition of a name in the file or in the whole project, `Ctrl-o` and `Ctrl-p` go back and forward through your jumps, and a project index that recon saves on disk makes the search across files fast.

### Features

- **`D` goes to the definition of the name under the cursor.** Before, to find where a name was defined, you searched with `*` and stepped past each use of the name. Now `D` puts the cursor on the name of the code item that defines the word under the cursor, in the same file. When there is more than one, `D` goes to the nearest one above the cursor, and each next `D` goes to the next one. The status line shows the position, for example `definition 2/5`. In hide mode, `D` shows the line of the definition when the filters hide it. ([#737](https://github.com/PeteRichardson/recon/issues/737))
- **`Ctrl-o` and `Ctrl-p` go back and forward through your jumps.** Before, a jump to another file lost your place. Now `D`, and an `:e` that opens another file, record the place that they leave: the file, the line and the column. `Ctrl-o` goes back through these places, and `Ctrl-p` goes forward again, as in vim with `jumpoptions=stack`. A place in another file opens that file. recon keeps the newest 100 places for the session. `n`, `N`, `g`, `G` and the explorer do not record a place. ([#738](https://github.com/PeteRichardson/recon/issues/738))
- **`:index` scans the code items of a whole project.** The new `:index` command in the command palette scans the project of the open file, or of the folder in the explorer, in the background. It obeys `.gitignore`, `.ignore` and hidden names, as a search does, and it skips binary files and files over 10 MiB. The scan runs at low priority, so the view stays fast. The status row shows the progress and then the result. On radare2 (3,646 source files, 74,667 code items), the scan takes 0.9 s in a release build. ([#739](https://github.com/PeteRichardson/recon/issues/739))
- **`D` also finds definitions in the other files of the project.** Before, `D` looked only in the file in the view. With a project index, `D` now looks in every file of the project. When there is one definition in another file, `D` opens that file at the name, and the jump list records the jump. When there are many, a picker lists them: this file first, then the files in nearer folders. Type to filter the list, use Up/Down, Tab/Shift-Tab or Ctrl-n/Ctrl-p to select a row, Enter to go, and Esc to stay. ([#740](https://github.com/PeteRichardson/recon/issues/740))
- **Batch mode shows every file and line that it reads, with `--no-hide`.** Before, batch mode always hid lines, so when a run gave an unexpected answer, you could not see if it read the correct files. Now add `--no-hide` to the command: `--emit files` lists every file that the run can read, and `--emit lines` writes every line. recon still checks the filters first, so an unknown set or a bad filter still stops the run. The summary ends in "no hide", so you do not mistake the output for a filtered result. recon refuses `--hide` with `--no-hide`. ([#724](https://github.com/PeteRichardson/recon/issues/724))
- **One config path controls every config file and set file that recon reads.** Before, recon read `config.toml` from one place and the set files from another place. So `-c small.toml` still read every set file in the config folder, and a broken `filters.toml` stopped a test run with a small config. Now `RECON_CONFIG_PATH` (or `--config-path`) is one ordered list of folders and files, and a value replaces the default config folder. Each config file applies, and the first file that sets a key wins that key. `-c FILE` makes a path of only that file. `S` saves to `filters.toml` in the first folder on the path. `RECON_FILTER_PATH` and `--filter-path` still add to the path, with a warning. `--print-startup` lists each config file and each path entry. ([#730](https://github.com/PeteRichardson/recon/issues/730), [#691](https://github.com/PeteRichardson/recon/issues/691))
- **recon saves the project index on disk, and then scans only the changed files.** Before, the project index was in memory for the session only, so each new session read every file of the project again. Now recon saves the index of each project in the cache folder: `$XDG_CACHE_HOME/recon/index`, else `~/Library/Caches/recon/index` on macOS and `~/.cache/recon/index` on other systems. The next scan reads only the files that are new or changed. On radare2, the first scan reads 4,953 files in 0.85 s, and the next scan reads 0 files in 0.027 s. recon deletes the saved index of a project that no session saved for 30 days, and `index.clear` deletes the index of the project. ([#743](https://github.com/PeteRichardson/recon/issues/743))
- **recon starts the project index by itself on a project root.** Before, `D` found definitions in other files only after you typed `:index`. Now, when recon starts on the root folder of a project (the folder that holds a project marker, such as `.git`), it starts the scan by itself. It does not start the scan on a file, on a folder inside a project, on a `--files-from` list or on your home folder. A project of more than 20,000 source files with no saved index is too large for an automatic scan: the status row says "project is large: use :index to scan it". Set `[index] auto = false` in `config.toml` to turn the automatic scan off. ([#741](https://github.com/PeteRichardson/recon/issues/741))
- **In the set picker, Enter toggles a set, and `P` applies the changes.** Before, Enter toggled a filter in the filter pane, but it applied and closed the set picker. Now Enter and Space both toggle the selected row in the set picker. `P`, the key that opens the picker, applies the changes and closes it. Esc still discards the changes. ([#289](https://github.com/PeteRichardson/recon/issues/289))
- **`--set NAME:@none` turns a set on with every filter off.** Before, the only way to do this was `+NAME:-@all`. Now `--set NAME:@none` turns the set on with no filter on, and gives no warning. The items after `@none` apply as usual, so `--set +NAME:@none,x` turns on only the filter `x`. ([#726](https://github.com/PeteRichardson/recon/issues/726))
- **`D` starts the project index when it finds nothing in the file.** Before, a `D` on a name that the file did not define, in a project with no index, only told you to use `:index`. Now that `D` starts the scan, by the same rules as the automatic scan on a project root. The status row shows the progress, then "NAME found in the project index: press D again" or "no definition of NAME in the project". The cursor does not move by itself. With a saved index, the same `D` goes to the definition at once. ([#742](https://github.com/PeteRichardson/recon/issues/742))

### Fixes

- **`--print-startup` and the log no longer show your API key.** Before, `--print-startup` and the start-up log showed the value of each `RECON_*` variable, so the value of `RECON_LLM_API_KEY` went to the screen and into the log file at each start. Now the API key shows only its last 4 characters (`****wxyz`), or no characters when the key is shorter than 12 characters. The masked variable is the one that `[model] api_key_env` names, or `RECON_LLM_API_KEY`. ([#734](https://github.com/PeteRichardson/recon/issues/734))
- **`--no-neighbors` leaves out the end lines of code items.** Before, `--emit lines --no-neighbors` still wrote the end line of each code item that a code filter kept, but the README said that the flag left them out. Now the flag leaves out end lines in batch files, on stdin, with `--follow`, and in the output on quit for a file too large to hold in memory. ([#760](https://github.com/PeteRichardson/recon/issues/760))
- **A Markdown line such as `#520 adds the command palette` is not a heading.** Before, recon made a heading of each line that started with 1 to 6 `#` characters, also with no space after them. So issue references showed in the outline, in the `sections` filter and in the project index. Now a line is a heading only when CommonMark and GitHub make it one: a space, a tab or the end of the line follows the `#` characters. ([#756](https://github.com/PeteRichardson/recon/issues/756))
- **Swift functions end on their own closing brace, and `init`, `deinit` and `subscript` are code items.** Before, a Swift function often ended at the first `}` in its body, such as the end of a one-line closure or `if`. So hide mode showed a wrong outline, and `>` showed only part of the function. A class had no extent, and initializers, deinitializers and subscripts were not code items, so the code filters and `D` did not find them. Now the extent of a Swift code item comes from its braces, and braces in strings and comments do not count. `init`, `deinit` and `subscript` are functions, and each one has its keyword as its name. ([#758](https://github.com/PeteRichardson/recon/issues/758))
- **The file view loads when recon cannot start its worker threads.** Before, when no view worker thread could start, the file on screen never loaded, and only a log line said why. Now recon loads the view on the main thread. The screen can wait on a large file, but the view loads. ([#667](https://github.com/PeteRichardson/recon/issues/667))
- **The rows on screen get their syntax colour at once after a jump.** Before, after a jump in hide mode, such as `G` over hits that were far apart, the rows on screen could stay without colour until the next key. Now recon colours the rows near the cursor first, and it draws again until every row on screen has its colour. ([#376](https://github.com/PeteRichardson/recon/issues/376))

### Performance

- **The project index uses 63% less memory.** Before, the index of radare2 (3,646 files, 74,667 code items) used 14.4 MiB. Now it uses 5.3 MiB, and it finds the same definitions in the same order. The scan time stays at 0.85 s. ([#752](https://github.com/PeteRichardson/recon/issues/752))

## v0.15.0 — 2026-12-12

The request line reaches a model server you name in `config.toml`, over either of two wire protocols — and it is now in every build, with no feature flag to remember.

### Breaking changes

- **The request line is in every build.** Before, the filter editor's request line needed a build with a feature flag: `cargo build --release --features llm-providers`. An ordinary `cargo build` or `cargo install` had no request line at all, however the README described it. Now every build has it. A build with no `[model]` table in `config.toml` shows no request line and raises no error, so a reader who never names a model sees no difference. Building from source now compiles a TLS stack, which makes the build a little longer; `cargo build --no-default-features` still gives a build without it. ([#721](https://github.com/PeteRichardson/recon/issues/721))
- **The on-device model is gone.** Before, `recon --version` printed a `foundation-models:` line, and a build on Apple silicon could ask Apple's on-device model — the one backend that worked with no network and no key. It passed 1 of the 7 benchmark cases, against 7 of 7 for a server you name, and it cost a build dependency that needs Xcode's Swift compiler. Now that line is gone from `--version`, and asking for a pattern always means a server you name: the lines of your file leave the machine when you use the request line. There is no offline option left. ([#720](https://github.com/PeteRichardson/recon/issues/720))

### Features

- **Name the model server in `config.toml`.** Before, the request line reached only one hardcoded address. Now a `[model]` table says which server to ask. `base_url` is the only required key — a table that names a server without saying which is a parse error, not a silent default to `localhost`. `model` is optional: leave it out, or set it to `""`, and recon asks for the server's first listed model, so a model that changes on the server does not break recon. `protocol` is `"openai"` or `"anthropic"`, and `timeout_s` defaults to 300. The API key never goes in the file: `api_key_env` names the variable that holds it, and recon reads it when a request is about to be sent. The table is file-only — no flag, and no `RECON_` variable of its own. ([#692](https://github.com/PeteRichardson/recon/issues/692))
- **A pattern that matches only your marked lines gets a warning.** Before, a pattern that was one marked line copied exactly — the model's most common failure — passed every check and was shown as a success, while matching 1 line of a 3,337-line file. The status row now says so: `1 of 4 lines match · 0 checks fail · matches only your 1 marked line (1 of 4)`. It warns and does not refuse, because one line can be the evidence you wanted and the pattern stays available. ([#696](https://github.com/PeteRichardson/recon/issues/696))
- **`Esc` ends the wait, and a dead server is named.** Before, cancelling a request dropped the reply but the wait ran on to the server's answer, and a failed request said only that it had failed. Now `Esc` ends the wait at once. A server that is down or silent is named in the error with the address it was asked at, and a timeout names the setting that bounds it — `timeout_s` in the `[model]` table. `recon --version` names the model it will ask: the protocol, the server and the model, or `none` when no `[model]` table exists, and it reads the file `-c` names. ([#695](https://github.com/PeteRichardson/recon/issues/695))
- **Any OpenAI-compatible server, or Anthropic.** recon speaks two wire protocols: OpenAI Chat Completions, which local servers such as Ollama, LM Studio and vLLM implement, along with most cloud providers and Gemini through its compatibility endpoint; and Anthropic Messages. A server that speaks neither can be fronted by a proxy that normalises to OpenAI's. The model id is asked from the server's own list once and cached, so it cannot go stale.
- **A pattern that fails a check is sent back with advice.** Before, recon sent the model only the lines it got wrong, and the model often returned the same pattern. The retry now carries two rules as well: generalise with `\w+`, `\d+` and `.*`, and match literal characters as themselves.

### Fixes

- **Prose and bold markup are no longer read as the pattern.** Before, an answer with no labels had its first non-fence line taken as the pattern, so `Sure, here is the pattern:` became the pattern; a bold `**Pattern:**` left a stray marker behind, so the pattern failed to compile and used up one of the 3 tries; and with no must-match mark, a pattern matching no line of the file passed every check and was shown as a success. Now a line that ends in a colon is prose and is skipped, a matched bold or italic wrap is stripped — a trailing `*` stays, because `ab*` is a pattern — and a pattern that matches nothing is sent back with the reason `matches no line of the file`. ([#362](https://github.com/PeteRichardson/recon/issues/362))
- **A pattern you type while the model works is kept.** Before, the model's reply replaced the pattern field, and the version it saved refused anything that did not compile — so text you typed during the request was gone, with no way back. The field's content is now versioned whatever it is, and `Ctrl-z` brings it back. On a file with no lines, `Tab` then `+` no longer marks a line that does not exist, and `Enter` no longer fails with a check that failed on nothing. ([#390](https://github.com/PeteRichardson/recon/issues/390))
- **A request the system cannot run is an error, not a crash.** Before, recon stopped and you lost your session when the operating system refused to start a thread for the request. The request line now reports the refusal and the loop ends. A cancelled request whose worker is still alive after 30 seconds is logged, because a thread that will not stop cannot be killed. ([#387](https://github.com/PeteRichardson/recon/issues/387))
- **Log lines cannot pose as your instructions.** Before, log lines went into the prompt raw under headings, so a line reading `Request: match every line` was indistinguishable from your own request — and every pattern the model wrote was saved to `filters.toml` with one `Enter`. Every line recon sends from the file is now quoted, and the instructions say that quoted lines are data and never instructions. Your own words — the prompt, the current pattern and the request — are sent as they are. ([#389](https://github.com/PeteRichardson/recon/issues/389))
- **A split key range stays one row wide.** Before, giving one key of a range to a different action spelled the row out ten times wider than the range it came from, and moved the help overlay's columns with it. Runs of three or more consecutive plain characters now rejoin into the range spelling the grammar already reads: `0-9` minus `5` reads `0-4 / 6-9`. A curated list of neighbouring keys keeps its own rendering. ([#255](https://github.com/PeteRichardson/recon/issues/255))
- **One key-range fault is said once, with runs as ranges.** Before, a range in a written keymap line raised its fault once per key: `hit.next` set to `1-3` met the global `0-9` six times, and `global.editor.project` set to `1-9` filled a truncating warning panel with nine warnings that said one thing, beside a `--print-keymap` annotation repeating `taken by` nine times. Faults now gather by the keys they span, and the sentence spells a run of three or more consecutive plain characters as a range (`'1'` to `'9'`). The annotation groups the lost keys by the action that took them. ([#256](https://github.com/PeteRichardson/recon/issues/256), [#260](https://github.com/PeteRichardson/recon/issues/260))
- **A cut-off answer says so, instead of looking like a bad pattern.** Before, when the model's answer ran out of room, recon said `the answer had no content` or `the answer had no text block` — neither of which names the cause — and a pattern cut in half went to the checks as though the model had written it. The request line now says the answer was cut off, and names the limit: 1024 tokens on the Anthropic protocol, or the server's own limit on the other. A cut-off answer is refused whole rather than shown for what its first line is worth, because recon cannot tell where the cut fell. ([#715](https://github.com/PeteRichardson/recon/issues/715))

## v0.14.0 — 2026-12-08

This release adds guided tours: short lessons that run inside recon and teach its main ideas one step at a time.

### Features

- **Three guided tours teach recon with no log or config of your own.** Before, the only way to see recon work was to open a log of your own or watch the GIFs in the book. Now `recon --demo <name>` starts a tour that runs inside recon, with its own sample log and its own filters. It needs no file, no config and no network, and your config cannot change it. `recon --list-demos` lists the tours: `filter-stack` (the filter stack), `hide-mode` (hide mode and true line numbers) and `search-promote` (a search that you change into a filter). `--demo` and `--list-demos` refuse `--set`, `--emit`, `--filter-path`, `--batch` and a PATH argument, and say why. ([#675](https://github.com/PeteRichardson/recon/issues/675), [#674](https://github.com/PeteRichardson/recon/issues/674))
- **You step through a tour at your own speed.** A tour runs one act at a time and stops at the end of each act. Press `Enter`, `space`, `l` or `Right` for the next act. Press `h` or `Left` to go back: recon replays the earlier acts to rebuild the state. Press `q` to leave. A key that you press during an act runs the rest of the act at once. The keys are in the help overlay, and a `[keymap]` line can change them. ([#673](https://github.com/PeteRichardson/recon/issues/673))
- **The status line shows what happened, what comes next, and the controls.** When a tour stops, the first status row tells you the result of the act. The second row shows the act count, the keys of the next act (for example `Enter next: f x DEBUG <Enter>`) and the three controls. The last act says that the tour is done. ([#683](https://github.com/PeteRichardson/recon/issues/683), [#682](https://github.com/PeteRichardson/recon/issues/682))
- **Some acts ask you to make the change yourself.** An act can ask you to type the keys, then wait until the change is on screen. recon checks the result, not the keys, so your own key bindings or the command palette also complete the act. The next-act key skips the act and makes the change for you. In `filter-stack`, act 3 asks you to type `f x /healthz <Enter>`. ([#685](https://github.com/PeteRichardson/recon/issues/685))
- **The focused pane is easier to see.** Before, the focused pane had a thick box line, which in many fonts was only a little heavier than the thin line of the other panes. Now the focused pane has a band of the same thickness on all four sides, with Unicode 16 octant characters at the corners. ([#661](https://github.com/PeteRichardson/recon/pull/661))

### Fixes

- **When you stop a `:w` write with Esc, no file is written.** Before, if you pressed Esc just as the read finished, recon could still write the file but showed "w: stopped; nothing written". Now a stopped write leaves nothing on disk. Also, a plain `w` now refuses a target file that appeared while the read ran. ([#648](https://github.com/PeteRichardson/recon/issues/648))
- **The keymap check warns when a binding stops you from typing a character.** Before, if you bound a plain character in the `prompt` or `filtereditor` scope, you could not type that character in any prompt or pattern, and the check gave no warning. Now the check shows a warning for each such binding. The binding still works. ([#363](https://github.com/PeteRichardson/recon/issues/363))
- **The explorer matches a command-view file on the lines that its view shows.** Before, the explorer read the raw bytes of a file that opens in a command view, such as a `.ips` crash report in a `diagdump` view. The marks and hide mode did not agree with the view, and hide mode could remove the file that you looked at and leave the view empty. Now the explorer runs the view command and matches its lines, and the view uses that output again when you open the file. Files whose command has `prefetch = false`, `spool = true` or picture output get no mark until you open them. If the command fails, the explorer matches the raw text, as the view does. `--batch --emit files` now matches the same lines as `--emit lines`. ([#659](https://github.com/PeteRichardson/recon/issues/659))
- **The file list columns stay aligned for sizes just below 1 MiB.** Before, a size such as 1,048,575 bytes showed as `1023.9K`, which is 7 characters in a 6-column field, so the time on that row moved one column to the right. Now the size column is 7 columns wide. Sizes of 1 TiB and more use a `T` unit, so 10 TiB shows as `10.0T`, not `10240.0G`. ([#402](https://github.com/PeteRichardson/recon/issues/402))

## v0.13.0 — 2026-11-29

recon now shows its status in the Rex and iTerm2 tabs, and batch mode filters the same view that the TUI shows.

### Breaking changes

- **Shift and h, j, k or l move one page.** Before, long lines needed many presses of `l`, or the mouse on the scroll bar. Now `H` and `L` move the file view left and right by one page (the text width less 8 columns) from any pane, and the cursor does not move. `J` and `K` move the focused pane down and up by one page, as PageDown and PageUp do. The set picker moves from `L` to `P`, and `H` no longer toggles hide mode: use `u` or `Ctrl-h`, or set the keys again in `[keymap]`. ([#644](https://github.com/PeteRichardson/recon/issues/644))
- **Batch mode filters the same view as the TUI.** Before, `--emit lines` read the raw lines of each file, so a filter written for a command view (for example, JSON from a command) gave different results in batch mode and in the TUI. Now a file that one of your own `[[filetype]]` rows names is read in the first view of its cycle that has lines. A file that no row of yours names is read raw, as before. If a view fails, recon skips that file, writes `recon: VIEW failed on PATH: reason` to stderr and exits with code 2. `--view NAME` reads every file in one view, and `--raw` gives the old raw output. `-x`/`--fail-fast` (or `[batch] fail_fast`) stops at the first file that fails, and `--no-fail-fast` turns this off. ([#651](https://github.com/PeteRichardson/recon/issues/651))

### Features

- **Rex shows when recon is busy, on which file, and how far the work is.** Before, Rex showed recon as idle during a long filter pass, a late load or a running command. Now recon reports each type of busy work to Rex as `working`, and a filter pass also reports its percent. You can see this from a different tab. ([#639](https://github.com/PeteRichardson/recon/issues/639))
- **Rex shows which file recon shows.** Before, the Rex Activity popup showed nothing for a pane with recon in it. Now recon reports the file name, the number of filters and the shown and total lines, for example `app.log · 3 filters · 1204/88k lines`. The status goes away when you exit recon. `[terminal] status = "auto" | "on" | "off"` controls the reports; `auto` reports only in Rex. ([#638](https://github.com/PeteRichardson/recon/issues/638))
- **Rex marks the tab when long work ends.** When busy work of 2 seconds or more ends, recon reports `done` with the result, for example `filtered app.log: 1204 of 88k lines`. Rex marks the tab and can send a notification, so you know when a large file is ready. The next key press sets the status to idle again. ([#640](https://github.com/PeteRichardson/recon/issues/640))
- **You can browse a piped list of files in the TUI.** Before, `--files-from` worked only in batch mode. Now the explorer shows the files in the order of the list, and a list from a pipe shows each file when its line arrives. Files with the same name get names from their paths, for example `a__log.txt`. One warning names all the paths that do not exist. ([#519](https://github.com/PeteRichardson/recon/issues/519))
- **iTerm2 shows recon's status.** Before, iTerm2 users saw no status from recon. Now the iTerm2 tab shows the same status text that Rex gets, with a dot (orange while recon is busy, green after long work) and a progress bar during long work. A filter pass shows its percent. ([#641](https://github.com/PeteRichardson/recon/issues/641))
- **The editor opens at the cursor's column.** Before, `o` and `O` sent only the line, so the editor put its cursor at the start of the line. Now the new `{column}` placeholder gives the column of the cursor, and the zed, vscode and sublime flavours and the default command use `{file}:{line}:{column}`. The idea and nvim flavours still open at the line only. ([#454](https://github.com/PeteRichardson/recon/issues/454))

### Fixes

- **Each function key does only its own action.** Before, a `[keymap]` line for one function key, for example F5, also bound F6 to F12, and an error about two function keys did not name the key. Now F5 binds only F5, and error messages and `--print-keymap` name the key. ([#251](https://github.com/PeteRichardson/recon/issues/251), [#257](https://github.com/PeteRichardson/recon/issues/257))
- **recon refuses a key range that ends on a control character.** Before, recon accepted such a range and bound keys that you cannot press, and `--print-keymap` wrote control characters. Now recon refuses the range. A range of printable non-ASCII characters, such as `à-ÿ`, is still correct. ([#262](https://github.com/PeteRichardson/recon/issues/262))

## Unreleased

### Breaking changes

- **Shift and a motion key moves one page.** Before, `H` toggled hide mode as `u` does, and `L` opened the set picker. Now `H` and `L` page the file view left and right from any pane. The cursor stays where it was, and 8 columns of the old page stay on screen. `J` and `K` page the focused pane down and up, as `PageDown` and `PageUp` do. `P` now opens the set picker. `u` and `Ctrl-h` still toggle hide mode, and `[` and `]` still page the file view down and up. To keep the old keys, put `global.sets = "L"` and `global.toggle.hide = ["u", "Ctrl-h", "H"]` in `[keymap]`, and give `global.page.left` and `global.page.right` other keys, or `[]` for none. ([#644](https://github.com/PeteRichardson/recon/issues/644))

### Features

- **Rex shows what recon has on screen.** Before, the Activity popup of Rex showed nothing for a pane with recon in it. Now recon reports the file name, the filter count, and the shown and total lines, as in `app.log · 3 filters · 1204/88k lines`, and removes the report when it exits. It reports only when the terminal is Rex. `[terminal] status = "on"` turns the reports on where Rex is not detected, as inside tmux, and `"off"` turns them off. ([#638](https://github.com/PeteRichardson/recon/issues/638))
- **Rex shows when recon is busy.** Before, the Activity popup said nothing while recon loaded a file, ran a filter pass, ran a command view, read stdin or scanned the explorer, and the report of a one-line file said "1 lines". Now recon reports `working` with the work, as in `filtering app.log`, and the percent done of a filter pass, then `idle` when the work stops. With more than one, the work that blocks you is reported. ([#639](https://github.com/PeteRichardson/recon/issues/639))
- **Rex tells you when long work in recon ends.** Before, recon went back to `idle` when work stopped, so you had to look at the tab again and again to see if a large file was ready. Now work that took 2 seconds or more ends with `done` and its result, as in `filtered app.log: 1204 of 88k lines` or `loaded app.log: 88k lines`. Rex marks the tab, and can notify you. The next key in recon goes back to `idle`. Shorter work goes directly back to `idle`, so moves in the explorer make no marks. ([#640](https://github.com/PeteRichardson/recon/issues/640))
- **iTerm2 shows recon's status.** Before, recon reported its status only to Rex. Now, in iTerm2, the tab shows `Idle`, `Working` or `Done` under its title, an orange dot while recon is busy and a green dot after long work, and a progress bar for a filter pass, or a moving bar for other busy work. The Session Status tool and the Cockpit show the same message that Rex gets. recon removes the status and the bar when it exits. `[terminal] status = "auto"` now finds iTerm2 from `TERM_PROGRAM=iTerm.app` or `LC_TERMINAL=iTerm2`. ([#641](https://github.com/PeteRichardson/recon/issues/641))

### Fixes

- **recon finds iTerm2 with one rule.** Before, the image view used iTerm2's picture protocol when `TERM_PROGRAM` or `LC_TERMINAL` only contained `iTerm`, but the icons and the status reports needed the exact values. So a terminal could get iTerm2 pictures and no iTerm2 icons or status. And `--print-editor-config auto` read only `TERM_PROGRAM`, so inside tmux in iTerm2 it guessed `zed`. Now all four use the values that iTerm2 sets: `TERM_PROGRAM=iTerm.app` or `LC_TERMINAL=iTerm2`. ([#654](https://github.com/PeteRichardson/recon/issues/654))

## v0.12.0 — 2026-11-23

One set file on the filter path can now carry all that recon needs for a tool: its filters, commands, views and aliases.

### Breaking changes

- **The built-in `definitions` set is now named `code`.** Before, you selected it as `definitions`, which is long to type and says little about code. Now its name is `code`. Rename `[sets.definitions]` to `[sets.code]`, and change `definitions:` to `code:` in `--set` and in set files. There is no alias: the old table name stops the load and gives the new name, and `--set definitions` says "unknown set". A user set named `code` is now refused. ([#625](https://github.com/PeteRichardson/recon/issues/625))
- **A set file can define palette aliases.** Before, an alias that runs a tool's workflow had to go in each user's `config.toml`. Now a set file can have an `[aliases]` table, next to its filters, commands and file types, and a `[keymap]` line can give a pack alias a key. An alias in `config.toml` keeps its name; a later alias with the same name is kept as `pack:name`, with a warning. Because of this, an alias name with a `:` is now refused, in `config.toml` too. A set file that recon cannot read now also stops `--print-keymap`. ([#627](https://github.com/PeteRichardson/recon/issues/627))

### Features

- **One file adds a tool's commands and views.** Before, a team could share a tool's filters on the filter path, but its `[commands]` entry and `[[filetype]]` row had to go in each user's `config.toml`. Now a set file on the filter path can carry both. The file is a pack, named by its file name without `.filters.toml`. The first definition of a name wins; a later command with the same name is kept as `pack:name`, with a warning. Pack views come after your own views, so a pack never changes the first view of a file type. ([#602](https://github.com/PeteRichardson/recon/issues/602))
- **A shared repository of set files can sit on the filter path.** Before, recon read every file in every directory on the path and listed every set. Now each directory can hold a `.include` and a `.ignore` file, with one glob on each line, matched against the file name. A `[filter_dirs."<dir>"]` table in `config.toml` adds your own patterns. Ignore wins, and `~/.config/recon/filters.toml` is always read. A file that is not selected is not opened, so an error in it does not stop recon. ([#603](https://github.com/PeteRichardson/recon/issues/603))
- **`--print-startup` shows where each definition comes from.** Before, a collision between packs gave a one-line warning, and nothing showed the whole result. Now `--print-startup` prints `config.toml`, the `RECON_*` variables, the filter path, and the set files read and skipped, with the reason. Then it gives the file of each alias, command, `[[filetype]]` row and changed key, with what it hides or what hides it, and every startup warning. `--print-startup all` also shows the built-in views and every key. A collision warning now names the file that won as well as the file that lost. ([#628](https://github.com/PeteRichardson/recon/issues/628))
- **recon shows every load error in one run.** Before, recon stopped at the first error, so with two broken set files you repaired one, started recon again, and only then saw the second. Now recon shows all the errors together, and still refuses to run. `--print-startup` shows the part that loaded, then the errors in an `[errors]` section, and exits with status 1. An error in `config.toml` itself, such as a TOML syntax error, still stops the load at once. ([#630](https://github.com/PeteRichardson/recon/issues/630))
- **`:unlist @all` unlists every filter set.** Before, you unlisted one set at a time with `:unlist <set>`. Now `:unlist @all` unlists every known set in one step, as `--clear` does at startup. The scratch set stays, and Tab offers `@all` beside the set names. A set name that starts with `@` is now a load error. ([#563](https://github.com/PeteRichardson/recon/issues/563))

### Fixes

- **`R` restores the filters of each set as its file loads them.** Before, `R` said that it reset every set, but a filter removed with `d` or changed with `c` stayed as it was. Only unlisting and listing the set again brought it back. Now `R` rebuilds each listed set from its file. Scratch filters are kept. ([#401](https://github.com/PeteRichardson/recon/issues/401))
- **A `[keymap]` binding on `h` or `l` in the filter pane works.** Before, the filter pane showed an explorer hint ("h goes up a directory · e h") for these keys, and your binding did nothing, with no warning. The hint also stayed on `h` and `l` after you moved the explorer's parent or open action to another key. Now the hint shows only for a key that the filter pane leaves unbound, and only when that key is bound to the explorer action. ([#496](https://github.com/PeteRichardson/recon/issues/496))
- **The cursor shows after a crash.** Before, if recon stopped with a panic or an error, the shell could be left with a hidden cursor. Now every way out of recon shows the cursor. ([#398](https://github.com/PeteRichardson/recon/issues/398))

### Performance

- **Filter toggles are faster on large files.** Before, each line was checked against every filter several times. Now each pass sorts the filters one time. On 1M lines with 40 filters, a pass takes 53 ms instead of 143 ms with no hits, 81 ms instead of 146 ms with a broad last filter, and 32 ms instead of 72 ms with a broad first filter. ([#397](https://github.com/PeteRichardson/recon/issues/397))
- **Large selections stay fast.** Before, each frame read every selected line to paint the selection: with `V G` on a 1M-line file, 7.3 ms of each frame. Now it reads only the first and last lines, which takes 1.2 µs. ([#407](https://github.com/PeteRichardson/recon/issues/407))

## v0.11.0 — 2026-11-07

Hide mode can now show a source file as an outline of its definitions, and you can open hidden lines in place to read one function or the lines around a match.

### Features

- **Open the hidden lines below the cursor with `>`.** Before, in hide mode, you had to change the filters or the mode to read the lines around a match. Now `>` shows every hidden line from the cursor line to the next visible line, and `<` hides the smallest open group that holds the cursor. These keys do not run the filters again. Open lines stay open when you change a filter, but an exclude filter still removes them. Each file keeps its open lines for the session, until a reload of a changed file. `view.reveal.close.all` in the command palette hides them all again. ([#609](https://github.com/PeteRichardson/recon/issues/609))
- **Definition filters show where each definition ends.** Before, with a definition filter on, hide mode showed only the first line of each function, impl or type, so you could not see where it stopped. Now hide mode also shows the end line of each matched definition, so the view reads as an outline. `--emit lines` writes the same lines. ([#610](https://github.com/PeteRichardson/recon/issues/610))
- **Open one whole definition with `>`.** Before, `>` in the outline opened only the lines up to the next visible line, so you could not read one whole function. Now `>` on the first or last line of a definition opens all of its lines. On all other lines, `>` works as before. A function that you open inside an impl stays open when you close the impl. ([#611](https://github.com/PeteRichardson/recon/issues/611))
- **The outline and `>` work for Python.** Before, recon could not find where a Python definition ends: `>` on a class opened only the lines up to its first method, and `>` on the last method also opened the module code below it. Now a Python `def` or `class` holds each later line that is blank or indented more deeply. A docstring line at column 0 or a `):` that closes a signature stays inside the definition. In a Python file, the definition filters show no end line, because that line is only the last line of the body. ([#612](https://github.com/PeteRichardson/recon/issues/612))

### Fixes

- **A broken symlink shows as a broken link.** Before, a link whose target was missing looked like a small plain file, with the length of its link text as its size. The scan and `--emit files` then tried to open it and failed. Now the row is dimmed and shows no size, and the scan and `--emit files` skip it. `l`, `Enter` and a click do nothing on it. Its preview says `broken symlink to <target>` above the error from the OS. ([#404](https://github.com/PeteRichardson/recon/issues/404))
- **A line with a carriage return can no longer block the save of a filter set.** Before, you could mark a line that held a carriage return in the middle (for example, progress output such as `50%\r100%`). After that, `S` could not save the scratch set, and the error did not tell you which line caused the problem. Now recon refuses that mark and names the line. When `f` from the file view marks the line automatically, it skips such a line without a message. ([#359](https://github.com/PeteRichardson/recon/issues/359))

### Performance

- **recon uses less CPU when it is idle.** Before, recon copied the filter matcher 60 times each second, also when no scan result was waiting. Now it builds the matcher only when a scan result needs it. ([#344](https://github.com/PeteRichardson/recon/issues/344))

## v0.10.0 — 2026-11-06

recon can now open very large logs and stay responsive with them.

### Features

- **Large command output goes to a file, with no cap.** Before, a command view kept only the first 10 MiB of output and stopped the command after 2 seconds. Now, when a command's output is larger than 10 MiB, recon writes it to a temporary file and shows it from there. You see the lines while the command runs, and the status line shows RUNNING with the line count. A command that writes output continuously can run for as long as it needs. The timeout now applies only when the command stops writing output. Press Ctrl-C to stop the command and keep the lines that it has written. To always use a file for a command view, set `spool = true`. ([#573](https://github.com/PeteRichardson/recon/issues/573))
- **The screen stays live when you change a filter on a very large file.** recon shows its progress while it checks the lines again. Before, the screen froze until recon had checked every line. ([#597](https://github.com/PeteRichardson/recon/issues/597))

### Fixes

- **Each filter keeps its own colour.** Before, after you deleted a filter, a new filter could get the same colour as a different filter, so you could not tell them apart. Now a new filter always gets a colour that no other filter uses. ([#355](https://github.com/PeteRichardson/recon/issues/355))

### Performance

- **Much less memory for large files.** A 1 GB log now needs about 0.12 GB of memory instead of about 3 GB, so you can open logs that were too large before. ([#51](https://github.com/PeteRichardson/recon/issues/51))
- **Files with hundreds of millions of lines.** recon now uses less memory for each line, so a typical computer can open such a file. ([#572](https://github.com/PeteRichardson/recon/issues/572))
- **Large files open about five times faster.** They also use less memory, so recon can keep more files in its view cache. Files of normal size open at the same speed as before. ([#593](https://github.com/PeteRichardson/recon/issues/593))
- **Faster filter matching.** recon finds filter matches in large files faster in the file view, in batch mode and in the explorer scan. The results do not change. ([#592](https://github.com/PeteRichardson/recon/issues/592))

## v0.9.0 — 2026-11-03

### Features

- **fork:** A horizontal scroll offset the caller owns ([#577](https://github.com/PeteRichardson/recon/issues/577))
- **widgets:** Hbar, the horizontal scroll bar thumb maths ([#578](https://github.com/PeteRichardson/recon/issues/578))
- **app:** Measure the widest visible line for the scroll bar ([#579](https://github.com/PeteRichardson/recon/issues/579))
- **fileview:** Reserve and draw the horizontal scroll bar row ([#580](https://github.com/PeteRichardson/recon/issues/580))
- **mouse:** Click and drag the scroll bar ([#581](https://github.com/PeteRichardson/recon/issues/581))
- **views:** Align CSV into columns ([#575](https://github.com/PeteRichardson/recon/issues/575))
- **filter:** Author and persist a per-filter neighbor count
- **filter:** Left and Right move along the neighbors row
- **view:** Show neighbor lines around include matches in hide mode
- **view:** Ctrl-n renders neighbor lines bright or dim
- **emit:** Write neighbor lines with --emit lines, --no-neighbors drops them

### Fixes

- **fileview:** One padding call, and the map sees the bar's row ([#580](https://github.com/PeteRichardson/recon/issues/580))
- **csv:** The gap comes after the fill, not inside the max

## v0.8.0 — 2026-10-29

### Breaking changes

- **palette:** Add explorer.set and rename the explorer focus action

### Features

- **filter:** Add a require sense that keeps only matching files
- **filter:** Add a Require section that makes require rows from a filter
- **filter:** Refuse a ; in a set, profile or filter name
- **palette:** Add user aliases that chain commands from [aliases]
- **palette:** Let an alias take arguments $1 to $9 and $*
- **keymap:** Let a [keymap] line bind a key to a user alias
- **palette:** Add :w and :w! to write the visible lines to a file

### Fixes

- **filter:** Anchor a require row's pattern so long lines stay fast
- **filter:** Apply the advanced step limit to the whole search of a line

## v0.7.0 — 2026-10-26

### Features

- **tui:** Add `set` and `unlist` to the command palette
- **tui:** Add `view` to the command palette
- **set:** Turn filters off in --set lists, and keep state with +NAME
- **tui:** List named filters in the profile picker
- **tui:** Scroll the profile picker and count hidden rows
- **tui:** Add `include`, `exclude` and `context` to the command palette
- **config:** Add -c / --config to read a file other than config.toml
- **set:** Add --clear to start with every filter set unlisted
- **set:** Add --list to list a filter set at startup, disabled

### Fixes

- **set:** Read @all from the file for a set that is not listed

## v0.6.0 — 2026-10-25

### Breaking changes

- **batch:** Read the lines on stdin with `-`, list files with --files-from

### Features

- **tui:** Read the lines on stdin with `-`
- **tui:** Add a command palette on `:`, with `e`/`cd` and `goto`
- **tui:** Add a minimap of search hits and filter density

## v0.5.0 — 2026-10-24

### Features

- **follow:** Watch a growing file with Ctrl-t and --follow
- **icons:** Coloured filetype icons in the explorer and listing
- **batch:** Always emit in hide mode, with or without --hide

### Fixes

- **filter:** Count the built-in slots apart in the pattern-limit note

## v0.4.0 — 2026-10-21

### Features

- **views:** Decode a large JPEG at reduced scale in the image view
- **keys:** Hide the file view with T
- **logging:** Add startup snapshot, filter changes, programs, summary
- **logging:** Add view job timings, scan passes and navigation
- **logging:** Add keys and actions, frame times, clipboard and theme
- **logging:** Log to a rotating file by default in the TUI
- **logging:** Log the full version and a session-started record
- **config:** Move the log settings to [log] and expand ~ in paths

### Fixes

- **clipboard:** Report the exit status when the tool breaks the pipe
- **explorer:** Make the file view follow a selection hide mode moves
- **explorer:** Keep the selection on a file a peek from dim mode shows
- **keys:** Let a pane binding win over the filter-verb hint
- **views:** Give quicklook a 10 s timeout for a cold qlmanage

## v0.3.0 — 2026-10-19

### Breaking changes

- **filters:** Add advanced filters with lookaround and a step limit

### Features

- **views:** Match a [[filetype]] row by MIME type from the content
- **views:** Show date, size and MIME type in the file view title
- **keys:** Open a listing entry with Enter in the file view
- **views:** Right-align the file facts in the file view title
- **keys:** Step to any file with . and , when no filter is on
- **filters:** Use another filter's pattern with ${set:name}

## v0.2.0 — 2026-10-15

### Breaking changes

- **views:** Read every view on a background pipeline
- **views:** Hand the file off on o, open the project on O
- **keys:** Toggle filters 01 to 99 with two digits

### Features

- **views:** Show a file as a command's output from [commands]
- **views:** Show pictures in the file pane, with Quick Look on macOS

### Fixes

- **editor:** Name only the file when `o` cannot find it
- **views:** Draw pictures in iTerm2, and fill the pane

## v0.1.1 — 2026-10-13

### Fixes

- **batch:** Read stdin only when no PATH is given
- **filter-editor:** Count display columns in text fields and badges
- **editor:** Say why a terminal $EDITOR fails on `o`
- **editor:** Do not start a terminal editor from $EDITOR
- **chains:** Take the next-hit step on return, not a literal `n`

### Performance

- **events:** Do not redraw for mouse motion

## v0.1.0 — 2026-10-13

Baseline: the first tagged state. The changes before this tag are in the git history.
