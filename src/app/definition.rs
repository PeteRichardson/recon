//! `D` (#737): go to the code item that the word under the cursor names,
//! in the same file.

use super::App;
use super::viewport::{NO_WORD, is_word_char};
use crate::filter::Verdict;

impl App<'_> {
    /// `D`: put the cursor on the name of a code item that the word under
    /// the cursor names.
    pub(super) fn jump_to_definition(&mut self) {
        let Some(word) = self.word_under_cursor() else {
            self.report(NO_WORD, false);
            return;
        };
        let items = self.document.scanned_code_items();
        if items.names.is_empty() {
            self.report("no code items in this file", false);
            return;
        }
        let mut rows: Vec<usize> = items
            .names
            .iter()
            .filter(|name| name.text == word)
            .map(|name| name.row)
            .collect();
        rows.dedup();
        if rows.is_empty() {
            self.report(&format!("no definition of {word} in this file"), false);
            return;
        }
        // No reveal shows a line that an exclude filter removes.
        let verdicts = self.document.verdicts();
        rows.retain(|&row| verdicts.get(row) != Some(&Verdict::Excluded));
        let Some(index) = choose(&rows, self.cursor_source()) else {
            let text = format!("an exclude filter removes every definition of {word}");
            self.report(&text, false);
            return;
        };
        let target = rows[index];
        self.record_jump();
        self.reveal_line(target);
        self.land_on(target);
        let column = self
            .document
            .lines()
            .get(target)
            .map_or(0, |line| name_column(&line, &word));
        self.view.set_cursor_col(column);
        self.report(&format!("definition {}/{}", index + 1, rows.len()), false);
    }
}

/// Which of `rows`, the lines that start a code item of the name, in
/// order, `D` goes to from the line `here`. On one of them, the next one,
/// round the file: so a second `D` needs no state to cycle. Elsewhere,
/// the nearest one above `here`, or else the first one.
fn choose(rows: &[usize], here: usize) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    let above = rows.partition_point(|&row| row < here);
    Some(match rows.get(above) {
        Some(&row) if row == here => (above + 1) % rows.len(),
        _ => above.saturating_sub(1),
    })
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
