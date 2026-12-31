//! Keeping the document and the file view in step with the filters.

use super::App;
use crate::document::Document;
use crate::scan::Stamp;
use crate::widgets;

impl App<'_> {
    /// Take the view's current contents as the document to filter.
    ///
    /// The view owns the reading — including its preview truncation and its
    /// error messages — so the document follows it rather than re-reading.
    /// Note the consequence: while a file is only previewed (the view
    /// truncates large files), the document holds just that preview, so
    /// filters see only the truncated slice until the view is focused and
    /// loads the file in full.
    ///
    /// `stamp` is the file's, as the load read it before the file: what
    /// says whether the reveals kept for it are rows of these lines (#609).
    /// `None` for lines that are not a file's.
    pub(super) fn sync_document(&mut self, stamp: Option<Stamp>) {
        let lines = self.view.source().clone();
        // The hide toggle describes how the user is reading, not which file
        // they are reading, so it outlives the document exactly as the filter
        // set does — and for the same reason. The filters survived a load
        // only because `App` owns them separately from the `Document` this
        // line replaces; the mode lives *on* the document, so without
        // carrying it across, every load and every explorer preview silently
        // reset it to `Mode::default()`.
        //
        // That made the toggle almost unusable for its main purpose: skimming
        // a directory for the files a filter actually matches means moving
        // the explorer's selection, and every move fired a `Preview` through
        // here and undid the `Ctrl-H` that made the skim possible.
        let mode = self.document.mode();
        // A pass judges the lines of the document this replaces.
        self.filtering.stop();
        self.code_item.shows(self.view.filename());
        self.document = Document::for_file(self.view.type_name(), lines);
        self.set_mode(mode);
        let reveals = self.kept_reveals.loaded(self.view.filename(), stamp);
        self.document.set_reveals(reveals);
        // The anchor was a line of the document this just replaced (#67).
        self.visual = None;
        // The buffer the view is showing belongs to the *previous* document,
        // so the record of what it was built from is meaningless now.
        // Clearing it forces the next `apply_view` to rebuild: two different
        // documents can easily carry an equal generation — every fresh one
        // starts at 0, and reloading the same file with a filter active
        // lands on the same count every time — which would otherwise leave
        // the just-loaded, unfiltered buffer in place under numbers and
        // styles sized for the filtered subset.
        self.last_generation = None;
        // Both halves of the rebuild-skip key, or the surviving half could
        // still match and skip a rebuild this just decided is owed.
        self.last_window = None;
        // A fresh document's counters start from 0 again, so the map's key
        // could match one built for the previous file.
        self.minimap.forget();
        // And the same for the widest-line key (#579).
        self.hbar.forget();
    }

    /// Re-evaluate the filters and rebuild what the view shows, after a
    /// filter change. On a very large file the lines are judged on a
    /// worker, in blocks (#597).
    pub(super) fn refresh_view(&mut self) {
        self.clamp_filter_selection();
        if !self.start_pass() {
            self.judge_here();
        }
    }

    /// `refresh_view`, with every line judged before it returns: for a
    /// file just loaded, whose landing reads the verdicts of the whole file.
    pub(super) fn refresh_view_here(&mut self) {
        self.clamp_filter_selection();
        self.judge_here();
    }

    fn clamp_filter_selection(&mut self) {
        // Whatever changed the set may have changed how many filters there
        // are, so the pane's selection has to be pulled back into range (or
        // established at 0 on a set that just became non-empty) before
        // anything else runs. Every mutation path — `add_filter`,
        // `add_excluding_filter`, and the pane's own toggle/delete — funnels
        // through `refresh_view`, so putting the call there rather than at
        // each call site means a future fourth path cannot forget it.
        let rows = widgets::filterlist::rows(&self.filters).len();
        self.filters_pane.clamp_selection(rows);
    }

    /// Judge every line on this thread, and rebuild what the view shows.
    pub(super) fn judge_here(&mut self) {
        self.filtering.stop();
        // The cursor is a source line index for the duration of the rebuild:
        // its row in the view is only meaningful against the old visible list.
        let cursor_source = self.cursor_source();
        self.document.evaluate(&self.filters);
        self.filters.note_over_limit(self.document.over_limit());
        self.apply_view(cursor_source);
    }

    /// List or unlist each `(set, listed)` the set picker hands back (#284),
    /// then update the view once.
    ///
    /// The filter pane's cursor stays on the row it was on when that row is
    /// still there. Its index can move — a set above it may have gained or
    /// lost its rows — so it is followed by what it addresses, not by its
    /// position. A row that went with its set leaves the cursor where
    /// `refresh_view`'s clamp puts it.
    pub(super) fn apply_listing(&mut self, changes: &[(usize, bool)]) {
        if changes.is_empty() {
            return;
        }
        self.relist(|app| {
            for &(set, listed) in changes {
                if app.filters.set_listed(set, listed) {
                    let name = app.set_name(set);
                    let verb = if listed { "list" } else { "unlist" };
                    app.log_filters(format_args!("{verb} set {name:?}"));
                }
            }
        });
    }

    /// Run `change`, which lists or unlists sets, then update the view once:
    /// the steps the set picker and the palette's `set` and `unlist` share.
    pub(super) fn relist(&mut self, change: impl FnOnce(&mut Self)) {
        // A list change ends a peek (#305): the flags come back first, so the
        // sets are listed and unlisted as they are, not as the peek shows
        // them. The capture is by filter id (#346), so it would survive the
        // change; ending the peek is what the picker promises.
        if self.peek.is_some() {
            self.toggle_peek();
        }
        let before = widgets::filterlist::rows(&self.filters);
        let selected = self
            .filters_pane
            .selected()
            .and_then(|index| before.get(index).copied());
        change(self);
        if let Some(row) = selected {
            let after = widgets::filterlist::rows(&self.filters);
            self.filters_pane.follow(row, &after);
        }
        self.refresh_view();
    }
}
