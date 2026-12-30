//! `D` (#737): go to the code item that the word under the cursor names:
//! in the same file, or with a project index in any file of the project,
//! with a picker when there are many (#740).

use super::App;
use super::loading::Landing;
use super::prompt::{PromptKind, SearchPrompt};
use super::viewport::{NO_WORD, is_word_char};
use crate::filter::Verdict;
use crate::keymap::ActionId;
use crate::lines::Lines;
use crate::path::lexical_absolute;
use crate::project_index::{Entry, read_lines};
use crate::syntax::Kind;
use std::path::{Path, PathBuf};

/// One definition in the picker.
#[derive(Debug)]
pub(super) struct Choice {
    path: PathBuf,
    row: usize,
    pub(super) kind: Kind,
    /// The path from the project root, and the line number: `src/lib.rs:4`.
    pub(super) place: String,
    /// The name after its parent (#796): `App::draw`.
    pub(super) name: String,
    /// The line, without its indent.
    pub(super) text: String,
    /// The column of the name in the line.
    column: usize,
}

/// The definitions of the word in the project, while the user picks one
/// (#740).
#[derive(Debug)]
pub(super) struct Picker {
    pub(super) choices: Vec<Choice>,
    /// The chosen definition, an index into `choices`.
    selected: usize,
    /// Whether a definition has a parent, so that the list shows the names.
    pub(super) qualified: bool,
    /// The first row of the list on the screen.
    pub(super) top: usize,
    /// What the reports add while the project index is not complete.
    note: &'static str,
}

/// What `D` adds to what it reports while the first scan of the project
/// runs: a definition it did not find can be in a file the scan did not
/// read yet.
const NOT_COMPLETE: &str = " (index not complete)";

impl Picker {
    /// The definitions that each word of `filter` is in, as indexes into
    /// `choices`: in the place, the name or the line, in any case.
    pub(super) fn matching(&self, filter: &str) -> Vec<usize> {
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        (0..self.choices.len())
            .filter(|&i| {
                let choice = &self.choices[i];
                let text =
                    format!("{}\n{}\n{}", choice.place, choice.name, choice.text).to_lowercase();
                words.iter().all(|word| text.contains(word.as_str()))
            })
            .collect()
    }

    /// Where the chosen definition is in `matching`: the selection, or
    /// the first row when the filter hides it. `None` when nothing
    /// matches.
    pub(super) fn chosen(&self, matching: &[usize]) -> Option<usize> {
        if matching.is_empty() {
            return None;
        }
        Some(
            matching
                .iter()
                .position(|&i| i == self.selected)
                .unwrap_or(0),
        )
    }

    /// Choose the next or the previous row of `matching`, round the list.
    fn step(&mut self, matching: &[usize], forward: bool) {
        let Some(at) = self.chosen(matching) else {
            return;
        };
        let len = matching.len();
        let next = if forward { at + 1 } else { at + len - 1 } % len;
        self.selected = matching[next];
    }
}

impl App<'_> {
    /// `D`: put the cursor on the name of a code item that the word under
    /// the cursor names. With a project index, the code items of the
    /// other files of the project count too, and a picker opens when
    /// there is more than one to go to. With no index, a name that the
    /// file does not define starts the scan of the project (#742).
    pub(super) fn jump_to_definition(&mut self) {
        let Some(word) = self.word_under_cursor() else {
            self.report(NO_WORD, false);
            return;
        };
        let file = lexical_absolute(self.view.filename());
        let mut here: Vec<Entry> = self
            .document
            .scanned_code_items()
            .names
            .iter()
            .filter(|name| name.text == word)
            .map(|name| Entry {
                path: file.clone(),
                row: name.row,
                kind: name.kind,
                parent: name.parent.clone(),
            })
            .collect();
        here.dedup_by_key(|entry| entry.row);
        let mut found = self.project_definitions(&word);
        if found.is_none() && here.is_empty() {
            if !self.index_on_miss(&word) {
                let text = format!(
                    "no definition of {word} in this file (use :index to look in the project)"
                );
                self.report(&text, false);
                return;
            }
            // A saved index serves, complete, at once (#743).
            found = self.project_definitions(&word);
            if !found.as_ref().is_some_and(|found| found.complete) {
                self.report("no definition in this file; indexing project…", false);
                return;
            }
        }
        let note = match &found {
            Some(found) if !found.complete => NOT_COMPLETE,
            _ => "",
        };
        let elsewhere: Vec<Entry> = found
            .map(|found| found.entries)
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.path != file)
            .collect();
        if here.is_empty() && elsewhere.is_empty() {
            if !note.is_empty() {
                self.miss_during_scan(&word);
            }
            self.report(
                &format!("no definition of {word} in the project{note}"),
                false,
            );
            return;
        }
        // No reveal shows a line that an exclude filter removes.
        let verdicts = self.document.verdicts();
        here.retain(|entry| verdicts.get(entry.row) != Some(&Verdict::Excluded));
        let rows: Vec<usize> = here.iter().map(|entry| entry.row).collect();
        let index = choose(&rows, self.cursor_source());
        match (rows.as_slice(), elsewhere.as_slice()) {
            ([], []) => {
                let text = format!("an exclude filter removes every definition of {word}{note}");
                self.report(&text, false);
            }
            (_, []) => {
                let target = rows[index];
                let column = self
                    .document
                    .lines()
                    .get(target)
                    .map_or(0, |line| name_column(&line, &word));
                self.go_to_definition(&file, target, column);
                let text = format!("definition {}/{}{note}", index + 1, rows.len());
                self.report(&text, false);
            }
            ([], [entry]) => {
                let column = read_lines(&entry.path)
                    .and_then(|lines| lines.get(entry.row).map(|line| name_column(&line, &word)))
                    .unwrap_or(0);
                self.go_to_definition(&entry.path, entry.row, column);
                self.report(&format!("definition 1/1{note}"), false);
            }
            _ => self.open_definition_picker(&word, &here, elsewhere, index, note),
        }
    }

    /// Put the cursor on the name of the definition at line `row` of the
    /// file at `path`, which opens when it is not the file in the view.
    fn go_to_definition(&mut self, path: &Path, row: usize, column: usize) {
        self.record_jump();
        if path == lexical_absolute(self.view.filename()) {
            self.reveal_line(row);
            self.land_on(row);
            self.view.set_cursor_col(column);
        } else {
            self.land_in(
                path,
                Landing::Reveal {
                    source: row,
                    column,
                },
            );
        }
    }

    /// Open the picker on the definitions of `word`: `here`, those of the
    /// file in the view, first, in file order; then those `elsewhere`, from
    /// the folder of the file out. `selected`, the definition that `D` in
    /// the file goes to, is chosen.
    fn open_definition_picker(
        &mut self,
        word: &str,
        here: &[Entry],
        mut elsewhere: Vec<Entry>,
        selected: usize,
        note: &'static str,
    ) {
        let root = self.index_root();
        let file = lexical_absolute(self.view.filename());
        let choice = |entry: &Entry, lines: Option<&Lines>| {
            let line = lines
                .and_then(|lines| lines.get(entry.row))
                .unwrap_or_default();
            let relative = entry.path.strip_prefix(&root).unwrap_or(&entry.path);
            Choice {
                path: entry.path.clone(),
                row: entry.row,
                kind: entry.kind,
                place: format!("{}:{}", relative.display(), entry.row + 1),
                name: format!("{}{word}", entry.parent),
                text: line.trim_start().replace('\t', " "),
                column: name_column(&line, word),
            }
        };
        let mut choices: Vec<Choice> = here
            .iter()
            .map(|entry| choice(entry, Some(self.document.lines())))
            .collect();
        let folder = file.parent().unwrap_or(&file);
        elsewhere.sort_by_key(|entry| distance(folder, entry.path.parent().unwrap_or(&entry.path)));
        let mut read: Option<(&Path, Option<Lines>)> = None;
        for entry in &elsewhere {
            if read.as_ref().is_none_or(|&(path, _)| path != entry.path) {
                read = Some((&entry.path, read_lines(&entry.path)));
            }
            let lines = read.as_ref().and_then(|(_, lines)| lines.as_ref());
            choices.push(choice(entry, lines));
        }
        let mut prompt = SearchPrompt::new(PromptKind::Definition);
        prompt.label = Some(format!("definition {word}{note}: "));
        prompt.definitions = Some(Picker {
            choices,
            selected,
            qualified: here
                .iter()
                .chain(&elsewhere)
                .any(|entry| !entry.parent.is_empty()),
            top: 0,
            note,
        });
        self.prompt = Some(prompt);
    }

    /// A key in the definition picker: the list keys choose a row, and
    /// Enter goes to it. `false` for any other key, which edits the line
    /// as in every prompt, and for every key in another prompt.
    pub(super) fn definition_key(&mut self, action: ActionId) -> bool {
        let Some(prompt) = self
            .prompt
            .as_mut()
            .filter(|prompt| prompt.kind == PromptKind::Definition)
        else {
            return false;
        };
        let forward = match action {
            ActionId::PromptCommit => {
                self.pick_definition();
                return true;
            }
            ActionId::PromptHistoryNext | ActionId::PromptComplete => true,
            ActionId::PromptHistoryPrev | ActionId::PromptCompletePrev => false,
            _ => return false,
        };
        if let Some(picker) = prompt.definitions.as_mut() {
            let matching = picker.matching(&prompt.pattern);
            picker.step(&matching, forward);
        }
        true
    }

    /// Enter in the picker: close it, and go to the chosen definition.
    /// Nothing when the line matches no definition.
    fn pick_definition(&mut self) {
        let Some(prompt) = self.prompt.as_ref() else {
            return;
        };
        let Some(picker) = prompt.definitions.as_ref() else {
            return;
        };
        let matching = picker.matching(&prompt.pattern);
        let Some(at) = picker.chosen(&matching) else {
            return;
        };
        let index = matching[at];
        let choice = &picker.choices[index];
        let (path, row, column) = (choice.path.clone(), choice.row, choice.column);
        let (total, note) = (picker.choices.len(), picker.note);
        self.prompt = None;
        self.swallow_next_enter = true;
        self.go_to_definition(&path, row, column);
        self.report(&format!("definition {}/{total}{note}", index + 1), false);
    }
}

/// How far the folder `to` is from the folder `from`: the steps up to the
/// folder that holds both, then the steps down from it.
fn distance(from: &Path, to: &Path) -> (usize, usize) {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    (
        from.components().count() - shared,
        to.components().count() - shared,
    )
}

/// Which of `rows`, the lines that start a code item of the name, in
/// order, `D` goes to from the line `here`. On one of them, the next one,
/// round the file: so a second `D` needs no state to cycle. Elsewhere,
/// the nearest one above `here`, or else the first one: 0 when `rows` is
/// empty, which is the first row after them in the picker.
fn choose(rows: &[usize], here: usize) -> usize {
    let above = rows.partition_point(|&row| row < here);
    match rows.get(above) {
        Some(&row) if row == here => (above + 1) % rows.len(),
        _ => above.saturating_sub(1),
    }
}

/// The character column of the first whole word `name` in `line`, or 0.
fn name_column(line: &str, name: &str) -> usize {
    line.match_indices(name)
        .find(|&(at, _)| {
            let before = line[..at].chars().next_back();
            let after = line[at + name.len()..].chars().next();
            !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
        })
        .map_or(0, |(at, _)| line[..at].chars().count())
}
