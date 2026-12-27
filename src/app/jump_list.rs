//! The jump list (#738): the places that jumps left, so that `Ctrl-o`
//! goes back to them and `Ctrl-p` goes forward again, as in vim.

use super::App;
use super::loading::Landing;
use crate::path::file_label;
use crate::views::Extent;
use std::path::{Path, PathBuf};

/// The most places the list keeps. A jump past it drops the oldest place.
const LIMIT: usize = 100;

/// A place in a file: its path, a source line and a character column.
#[derive(Debug, Clone)]
pub(super) struct Place {
    pub(super) path: PathBuf,
    source: usize,
    column: usize,
}

/// The places that jumps left, oldest first, for the session.
#[derive(Debug, Default)]
pub(super) struct JumpList {
    places: Vec<Place>,
    /// The place the last back or forward step went to. `places.len()`
    /// when the cursor is past the newest place: no step since a jump.
    at: usize,
}

impl JumpList {
    /// A jump leaves `here`. After a back step, the places after the step
    /// go, as in vim with `jumpoptions=stack`; past `LIMIT`, the oldest go.
    pub(super) fn record(&mut self, here: Place) {
        self.places.truncate(self.at + 1);
        self.places.push(here);
        let over = self.places.len().saturating_sub(LIMIT);
        self.places.drain(..over);
        self.at = self.places.len();
    }

    /// The place before the one at the cursor, `here`, past any place
    /// whose file is gone.
    fn back(&mut self, here: Option<Place>) -> Step {
        if self.at == self.places.len()
            && let Some(here) = here
        {
            // So that a forward step can come back here.
            self.places.push(here);
            self.at = self.places.len() - 1;
        }
        let mut skipped = None;
        while let Some(at) = self.at.checked_sub(1) {
            self.at = at;
            if self.places[at].path.is_file() {
                let place = Some(self.places[at].clone());
                return Step { place, skipped };
            }
            // The place at the cursor moves down into `at`.
            skipped = Some(self.places.remove(at).path);
        }
        Step {
            place: None,
            skipped,
        }
    }

    /// The place after the one that the last back step went to, past any
    /// place whose file is gone.
    fn forward(&mut self) -> Step {
        let mut skipped = None;
        while let Some(next) = self.places.get(self.at + 1) {
            if next.path.is_file() {
                let place = Some(next.clone());
                self.at += 1;
                return Step { place, skipped };
            }
            skipped = Some(self.places.remove(self.at + 1).path);
        }
        Step {
            place: None,
            skipped,
        }
    }
}

/// Where a back or forward step goes, and the file of the last place that
/// it skipped because the file is gone.
struct Step {
    place: Option<Place>,
    skipped: Option<PathBuf>,
}

impl App<'_> {
    /// The cursor's place, or `None` when the pane shows no file: a
    /// folder, a message, or a file that is still loading.
    pub(super) fn here(&self) -> Option<Place> {
        self.loading.shows_file().then(|| Place {
            path: self.view.filename().to_path_buf(),
            source: self.cursor_source(),
            column: self.view.cursor_col(),
        })
    }

    /// A jump is about to leave the cursor's place.
    pub(super) fn record_jump(&mut self) {
        if let Some(here) = self.here() {
            self.jump_list.record(here);
        }
    }

    /// `Ctrl-o`: go back to the place that the last jump left.
    pub(super) fn jump_back(&mut self) {
        let here = self.here();
        let step = self.jump_list.back(here);
        self.take_step(step);
    }

    /// `Ctrl-p`: go forward to the place that the last back step left.
    pub(super) fn jump_forward(&mut self) {
        let step = self.jump_list.forward();
        self.take_step(step);
    }

    fn take_step(&mut self, step: Step) {
        if let Some(place) = &step.place {
            self.go_to_place(place);
        }
        if let Some(path) = step.skipped {
            let name = file_label(&path);
            self.report(&format!("{name} is gone: the jump list skips it"), false);
        }
    }

    /// Put the cursor on `place`.
    fn go_to_place(&mut self, place: &Place) {
        let landing = Landing::At {
            source: place.source,
            column: place.column,
        };
        self.land_in(&place.path, landing);
    }

    /// Land in the file at `path`. Another file opens, and the explorer
    /// goes to its folder and selects it, so that the explorer and the
    /// view show the same file.
    pub(super) fn land_in(&mut self, path: &Path, landing: Landing) {
        if path == self.view.filename() {
            self.land(landing);
            return;
        }
        // The explorer asks for the file to load; the jump loads it here,
        // to land on the place and not at the top.
        let _ = self.explorer.go_to(path);
        self.open_view(path, Extent::Full, landing);
    }
}
