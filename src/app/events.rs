//! The event loop's input side: read an event, and send it where it goes.

use super::App;
use super::prompt::{Origin, SearchPrompt, SetsOrigin};
use crate::widgets::{self, Focus};
use color_eyre::Result;
use crossterm::event::{self, KeyCode};
use std::time::Duration;

impl App<'_> {
    /// Handle any events that have occurred since the last time the app was
    /// rendered, and say whether anything changed.
    ///
    /// Still `Result`, unlike the rest of the chain: `event::poll` and
    /// `event::read` are genuine I/O and can genuinely fail. That is the whole
    /// distinction #80 draws — a `Result` here means something, precisely
    /// because the four functions below it no longer carry one they never use.
    ///
    /// The 1/60 s timeout stays. It is now a *wake* interval rather than a
    /// frame interval: the loop still comes back 60 times a second to check
    /// the editor channel, and draws only if it found something.
    pub(super) fn handle_events(&mut self) -> Result<bool> {
        // Here rather than in `handle_event`: an editor exits on its own
        // schedule, so nothing the user does is guaranteed to arrive after it.
        // The tour's clock first: a step that ran is a change like any
        // other drain's, and the loop draws it (#672).
        let drained = self.demo_tick()
            | self.drain_editor_outcomes()
            | self.drain_scan_results()
            | self.drain_views()
            | self.poll_stamps()
            | self.poll_follow()
            | self.poll_changed()
            | self.poll_filtering()
            | self.poll_code_items()
            | self.poll_stdin()
            | self.poll_links()
            | self.poll_spool()
            | self.drain_request()
            | self.poll_finish()
            | self.poll_write()
            | self.poll_index();
        let timeout = Duration::from_secs_f32(1.0 / 60.0);
        if event::poll(timeout)? {
            let event = event::read()?;
            return Ok(self.handle_event(event) || drained);
        }
        Ok(drained)
    }

    /// Dispatch a single event, then let the explorer's scan catch up, and
    /// say whether the screen needs drawing again.
    ///
    /// Split out from the polling loop so that it can be driven directly. The
    /// one thing added around `dispatch_event` is `refresh_scan`: the dispatch
    /// has two dozen early returns, and the scan guard has to run after every
    /// one of them.
    ///
    /// Mouse motion is dropped here, unseen (#378). Mouse capture turns on
    /// any-motion reporting, so a pointer crossing the window sends a stream
    /// of these, and nothing in recon reacts to one: a click, a drag and the
    /// wheel each have their own kind. Dispatching them cost a full frame
    /// each. Every other event still redraws.
    pub fn handle_event(&mut self, event: event::Event) -> bool {
        if let event::Event::Resize(..) = event {
            self.forget_cell_size();
        }
        if let event::Event::Mouse(mouse) = event
            && mouse.kind == event::MouseEventKind::Moved
        {
            return false;
        }
        // Its record (#492) is written after the dispatch, which is what
        // knows the action; whether a text field takes it is asked before,
        // as the dispatch can open or close one.
        let pressed = match &event {
            event::Event::Key(key) => Some(crate::keymap::normalise(*key)),
            _ => None,
        };
        let typing = self.prompt.is_some() || self.filter_editor.is_some();
        self.dispatched = None;
        self.dispatch_event(event);
        // An act the reader types completes when its expect holds (#685):
        // the key just dispatched is what may have made it hold.
        self.demo_check_completion();
        if let Some(pressed) = pressed {
            crate::logging::key(pressed, self.dispatched, typing);
            // The user is at the tab, so the `done` marker has done its job.
            if let Some(reports) = &mut self.status_reports {
                reports.seen();
            }
        }
        // Here, beside `refresh_scan`, for the same reason: the dispatch has
        // two dozen early returns and every one of them may have moved
        // focus (#67).
        self.drop_visual_outside_the_view();
        self.note_follow_cursor();
        self.refresh_scan(false);
        true
    }

    /// Dispatch a single event: app-wide keys first, then the focused widget.
    ///
    /// Returns nothing. Dispatch cannot fail: every arm either mutates `App`
    /// or hands the event to a pane that also cannot fail. It used to return
    /// `Result<()>`, which cost a `?` at both call sites and an `.unwrap()` in
    /// roughly a hundred tests, and taught a reader to skim past `?` in a file
    /// where `Config::load`, `editor_command` and `set_highlight` genuinely can
    /// fail (#80).
    pub(super) fn dispatch_event(&mut self, event: event::Event) {
        // First of all the guards. The panel is up before any key is read, so
        // it can never meet an open prompt, and taking the key here is what
        // stops the dismissing key from also quitting, moving a cursor or
        // opening an editor.
        //
        // Only a *key* closes it, for the reason the help overlay gives: mouse
        // capture is on, and a mouse crossing the terminal would wipe a notice
        // the user is still reading.
        // While `q` finishes the work `--emit` needs (#351, #352), only the
        // key that cancels it does anything: every other key and every mouse
        // event is dropped, so nothing can change what is being emitted.
        if self.state == super::AppState::Finishing {
            if let event::Event::Key(key) = event
                && self.keymap.resolve(
                    crate::keymap::Scope::Finishing,
                    crate::keymap::normalise(key),
                ) == Some(crate::keymap::ActionId::FinishingCancel)
            {
                self.dispatched = Some(crate::keymap::ActionId::FinishingCancel);
                self.cancel_finish();
            }
            return;
        }

        // The terminal's interrupt (#382), before every modal: raw mode turns
        // Ctrl-c into a key, and a prompt, a picker or the filter editor would
        // otherwise swallow it. Below the finishing guard, whose own
        // `finishing.cancel` ends the session the same way. A key rebound to
        // `global.interrupt` gets the same precedence, so a printable one is
        // never typed into a prompt.
        if let event::Event::Key(key) = event
            && self
                .keymap
                .resolve(crate::keymap::Scope::Global, crate::keymap::normalise(key))
                == Some(crate::keymap::ActionId::GlobalInterrupt)
        {
            self.dispatched = Some(crate::keymap::ActionId::GlobalInterrupt);
            self.interrupt();
            return;
        }

        if self.warnings_open {
            if matches!(event, event::Event::Key(_)) {
                self.warnings_open = false;
            }
            return;
        }

        // The status message lasts until the next *keypress*, and deliberately
        // not until the next event: mouse capture is on, so a click or a turn
        // of the wheel would wipe "zed: No such file or directory" off the row
        // before it could be read. (Motion never gets this far — see
        // `handle_event`.) `crossing` follows the same rule for the same
        // reason: its notice and the accent on the title are read at a
        // glance, and a mouse event must not wipe either before that glance
        // happens.
        if matches!(event, event::Event::Key(_)) {
            self.status_message = None;
            self.crossing = None;
            // The warning goes with the row it was on (#348).
            self.quit_confirmed = std::mem::take(&mut self.quit_warned);
        }
        // In demo mode the keys belong to the tour (#673), and so do the
        // mouse events: a key during a run skips to the end of the act
        // (#672), and at the boundary the three controls take the key —
        // next, back, quit — while every other key does nothing. The
        // dispatch below would otherwise let a stray key open a prompt or
        // move a cursor mid-tour, and a click opens the include prompt or
        // drags a divider; neither belongs to a tour the reader is
        // stepping through. The controls live in the keymap (#673), so a
        // `[keymap]` line rebinds them, and `demo_control` — not
        // `resolve` — is how they are found: outside demo mode the same
        // keys keep their normal meanings, and this guard is the only
        // thing that never runs then. It sits after the row is cleared,
        // so a control key takes a stale report — a step's refusal, say —
        // off the row the way every other keypress does.
        if self.demo.is_some() && matches!(event, event::Event::Key(_) | event::Event::Mouse(_)) {
            if self.demo_awaiting_reader() {
                // An act the reader types (#685): the reader drives. While
                // a prompt or the filter editor owns the screen, the keys
                // and clicks go to it untouched, the way the tour's clock
                // stops behind them. With nothing open, the controls still
                // take their keys — next skips the act and runs its steps
                // for the reader, back replays, quit quits — and every
                // other key falls through to the normal dispatch below, so
                // the reader's keys mean what they mean in that reader's
                // keymap. `handle_event` checks the act's expect after the
                // dispatch has run.
                if self.prompt.is_some() || self.filter_editor.is_some() {
                    if matches!(event, event::Event::Mouse(_)) {
                        return;
                    }
                    // A key falls through to the prompt or the editor.
                } else if let event::Event::Key(key) = event {
                    let pressed = crate::keymap::normalise(key);
                    if let Some(action) = self.keymap.demo_control(pressed) {
                        self.run_demo_control(action);
                        return;
                    }
                    // Any other key falls through to the dispatch below.
                } else {
                    return;
                }
            } else if let event::Event::Key(key) = event {
                let pressed = crate::keymap::normalise(key);
                if self
                    .demo
                    .as_ref()
                    .is_some_and(super::demo::Player::is_running)
                {
                    self.demo_skip_to_end_of_act();
                } else if let Some(action) = self.keymap.demo_control(pressed) {
                    self.run_demo_control(action);
                }
                return;
            } else {
                return;
            }
        }
        // A click is input too: it ends a pending digit (#340), and the
        // `filter 4_` that shows it, so no later digit pairs with one that
        // is no longer on the screen.
        if let event::Event::Mouse(mouse) = event
            && matches!(mouse.kind, event::MouseEventKind::Down(_))
            && self.pending_digit.take().is_some()
        {
            self.status_message = None;
        }

        // An open prompt takes precedence over every other binding.
        if self.prompt.is_some() {
            if let event::Event::Key(key) = event {
                self.handle_search_key(key);
            }
            return;
        }

        // The overlay is dismissed by the next key, and that key does nothing
        // else — it is a reference you glance at and put away, so anything that
        // required aiming at a particular key to close it would be one more
        // thing to have read the README to know (#25).
        //
        // After the prompt guard, so `?` inside a prompt is typed rather than
        // acted on, and before every other binding, so the dismissing key
        // cannot also quit, move a cursor, or open an editor.
        //
        // Only a *key* closes it. Mouse capture is on, so a click or the
        // wheel would otherwise wipe the overlay mid-read — the same
        // reasoning `status_message` gets above.
        if self.help {
            if matches!(event, event::Event::Key(_)) {
                self.help = false;
            }
            return;
        }

        // The picker takes every key while open, like the search prompt:
        // `q` inside it means nothing, and `Enter` applies rather than
        // toggling whatever the pane has selected underneath. A key that
        // resolves to nothing in `Scope::Picker` is swallowed right here —
        // it is not handed to `Global` or any other scope, and `perform` is
        // never called without an action to give it (task 7, #199).
        if let Some(picker) = self.picker.as_mut() {
            if let event::Event::Key(key) = event {
                let pressed = crate::keymap::normalise(key);
                self.dispatched = self.keymap.resolve(crate::keymap::Scope::Picker, pressed);
                if let Some(action) = self.dispatched {
                    match picker.perform(action) {
                        widgets::picker::PickerOutcome::Open => {}
                        widgets::picker::PickerOutcome::Closed => self.picker = None,
                        widgets::picker::PickerOutcome::Chosen(name) => {
                            let set = picker.set;
                            self.picker = None;
                            if self.filters.apply_item(set, &name) {
                                let set = self.set_name(set);
                                self.log_filters(format_args!("item {name:?} of set {set:?}"));
                            }
                            self.refresh_view();
                        }
                    }
                }
            }
            return;
        }

        // The set picker is modal in the same way (#284), and swallows a
        // key that resolves to nothing in `Scope::Sets` for the same reason.
        if let Some(picker) = self.set_picker.as_mut() {
            if let event::Event::Key(key) = event {
                let pressed = crate::keymap::normalise(key);
                self.dispatched = self.keymap.resolve(crate::keymap::Scope::Sets, pressed);
                if let Some(action) = self.dispatched {
                    match picker.perform(action) {
                        widgets::setpicker::SetPickerOutcome::Open => {}
                        widgets::setpicker::SetPickerOutcome::Cancelled => self.set_picker = None,
                        widgets::setpicker::SetPickerOutcome::Applied(changes) => {
                            self.set_picker = None;
                            self.apply_listing(&changes);
                        }
                        widgets::setpicker::SetPickerOutcome::Search => {
                            let origin = Origin::Sets(SetsOrigin {
                                row: picker.selected(),
                                search: picker.search(),
                            });
                            self.prompt = Some(SearchPrompt {
                                origin: Some(origin),
                                ..SearchPrompt::default()
                            });
                        }
                        widgets::setpicker::SetPickerOutcome::NoHit => {
                            self.report("no more matches", false);
                        }
                    }
                }
            }
            return;
        }

        // The filter editor is modal too (#312). It swallows every event —
        // a mouse event as well, since nothing under it is on the screen.
        if self.filter_editor.is_some() {
            match event {
                event::Event::Key(key) => self.handle_filter_editor_key(key),
                // A drag along a line marks a phrase (#322).
                event::Event::Mouse(mouse) => self.handle_filter_editor_mouse(mouse),
                _ => {}
            }
            return;
        }

        // The bounce guard (#48). `Enter` both commits a prompt and toggles a
        // filter, and those are one keystroke apart, so the `Enter` that closed
        // a prompt must not fall through and switch a filter off.
        //
        // Placed after the prompt guard so it can only ever see the keypress
        // *following* the commit, and before every binding so no pane can act
        // on the swallowed key. Any other key means the user is still working
        // and the next `Enter` is meant.
        if let event::Event::Key(key) = event
            && std::mem::take(&mut self.swallow_next_enter)
            && key.code == KeyCode::Enter
        {
            return;
        }

        // The 400-line match this replaced (#199) is now a lookup plus a
        // match over actions, in `perform`: each arm there holds exactly the
        // body its key arm held here.
        if let event::Event::Key(key) = event {
            let pressed = crate::keymap::normalise(key);
            let action = self.resolve_key(crate::keymap::Scope::Global, pressed);
            // A pending first digit takes the next key before the keymap
            // does — see `pending_digit` (#340).
            if let Some(tens) = self.pending_digit.take() {
                if let KeyCode::Char(c) = pressed.code
                    && !pressed.ctrl
                    && !pressed.alt
                    && let Some(digit) = c.to_digit(10)
                {
                    self.toggle_numbered(tens * 10 + digit as usize);
                    return;
                }
                if action == Some(crate::keymap::ActionId::GlobalEscape) {
                    return;
                }
            }
            if let Some(action) = action {
                self.perform(action, pressed);
                return;
            }
            // A user alias's key (#559). After the global actions, which
            // cannot hold its key: `check` took it from them.
            if let Some(alias) = self.keymap.alias_for(pressed).map(str::to_string) {
                self.run_alias_key(&alias);
                return;
            }
        }

        if let event::Event::Mouse(mouse) = event
            && self.handle_divider(mouse)
        {
            return;
        }

        // A click that is not on a divider is aimed at a pane or the status
        // row (#58). Handled before the focused-pane dispatch below, because
        // the click decides which pane that is.
        if let event::Event::Mouse(mouse) = event
            && self.handle_click(mouse)
        {
            return;
        }

        // The wheel goes to the pane under the pointer, not the focused one
        // (#350) — so it is aimed like a click, and never reaches the
        // focused-pane dispatch below.
        if let event::Event::Mouse(mouse) = event
            && self.handle_wheel(mouse)
        {
            return;
        }

        // Filter pane keys are routed here rather than through the generic
        // `handle_events` dispatch below: applying them means mutating the
        // `ActiveFilters`, which only `App` owns, so `FilterList` cannot carry
        // them out itself — see `handle_filter_key`.
        if let event::Event::Key(key) = event
            && self.focus == Focus::Filters
        {
            self.handle_filter_key(key);
            return;
        }

        // Every `Scope::View` key resolves here rather than in the widget
        // itself: a few of these mean "the *document's* top" or
        // "the next paragraph anywhere", not "the top of the buffer that
        // happens to be loaded" (#7), and only `App` can see the document to
        // answer that. The rest could be left to the widget, but routing them
        // here too means the table — not a scattered arm — is the one place
        // plan 2b's rebinding has to reach.
        //
        // The old form of this intercept required `key.modifiers.is_empty()`,
        // and that guard *was* #250: a real terminal sets `SHIFT` on every
        // uppercase letter, so `G` carried it, failed the guard, and fell
        // through to the file view's own `G` arm, which only ever saw the
        // loaded buffer. The table normalises the key instead, so the scope
        // decides what a key means and the modifier cannot.
        //
        // An unresolved key is dropped here rather than handed on, and that
        // is what extends the guarantee above from the bound keys to every
        // key. It used to fall through to the `Focus::View` arm below
        // carrying its original, un-normalised event, and the widget's old
        // key dispatch matched on the character alone (`..` on the modifier
        // fields) — so an unbound *modified* key, `Alt-j` for instance,
        // reached the file view and moved the cursor as if the modifier were
        // never pressed, forcing a truncated preview to a full load on the
        // way in. The explorer and
        // the filter pane never had that gap: both resolve through their own
        // scope and drop an unresolved key rather than forwarding the raw
        // event (`Scope::for_focus` below; `handle_filter_key`). The view
        // matches them now.
        //
        // `[`/`]` are untouched by this, though the widget acts on them and
        // `Scope::View` has no row for either: they resolve in
        // `Scope::Global` above, which is checked first, and
        // `GlobalPageDown`/`GlobalPageUp` hand the widget its action
        // directly.
        if let event::Event::Key(key) = event
            && self.focus == Focus::View
        {
            let pressed = crate::keymap::normalise(key);
            match self.resolve_key(crate::keymap::Scope::View, pressed) {
                Some(action) => self.perform(action, pressed),
                None => self.hint_filter_verb(pressed),
            }
            return;
        }

        match self.focus {
            // The only call site `Scope::for_focus` has (#199): the
            // explorer's key resolves in its own scope here, then
            // `perform_on_explorer` carries out whatever it named.
            Focus::Explorer => {
                if let event::Event::Key(key) = event {
                    let pressed = crate::keymap::normalise(key);
                    match self.resolve_key(crate::keymap::Scope::for_focus(self.focus), pressed) {
                        Some(action) => self.perform_on_explorer(action),
                        None => self.hint_filter_verb(pressed),
                    }
                }
            }
            // Every key returned above, and the view has nothing to do with
            // a mouse event `handle_click` and `handle_wheel` did not take —
            // a right click, say — so this drops it rather than promoting a
            // truncated preview on a click that meant nothing.
            Focus::View => {}
            // Unreachable: filter-pane keys returned above, through
            // `handle_filter_key`. Applying them means mutating the
            // `ActiveFilters`, and the pane only ever borrows one, so it
            // cannot carry out its own commands.
            Focus::Filters => {}
        }
    }

    /// Look `pressed` up in `scope`, and keep the answer as the action the
    /// key dispatched, for its record (#492).
    ///
    /// For a lookup the dispatch acts on. The two `hint_*_verb` hints and the two
    /// guards at the top of `dispatch_event` look keys up too, and keep
    /// `self.keymap.resolve`: a hint is not an action, and a guard's lookup
    /// that the guard does not act on says nothing about the key.
    pub(super) fn resolve_key(
        &mut self,
        scope: crate::keymap::Scope,
        pressed: crate::keymap::Key,
    ) -> Option<crate::keymap::ActionId> {
        self.dispatched = self.keymap.resolve(scope, pressed);
        self.dispatched
    }

    /// Say so, for one keypress, when a key the focused pane leaves unbound
    /// is a filter-pane verb, instead of doing nothing (#120 §9). Not a
    /// redirect: making `i` global would collapse `f i` and `i`, and
    /// `x`-not-`e` for exclude exists because `e` is a focus key. The chain
    /// stays the answer; the hint teaches it.
    ///
    /// Called only where the explorer and the view drop a key their own
    /// scope does not resolve, so a `[keymap]` line binding `a` in either
    /// pane wins over the hint by construction (#494). The key is a verb
    /// when `Scope::Filters` resolves it to one, so the hint moves with a
    /// rebound verb rather than staying on its default letter. The hint has
    /// no `ActionId` of its own: it is guidance, not a binding.
    fn hint_filter_verb(&mut self, pressed: crate::keymap::Key) {
        use crate::keymap::{ActionId, Scope};
        if let Some(action) = self.keymap.resolve(Scope::Filters, pressed)
            && let Some(verb) = filter_verb(action)
            && let Some(hint) = self
                .keymap
                .hint_for(action, verb, ActionId::GlobalFocusFilters)
        {
            self.report(&hint, false);
        }
    }

    /// Say so, for one keypress, when a key the filter pane leaves unbound
    /// is an explorer verb (#120 §9): `h` in the filter pane names `e h`
    /// rather than doing nothing. Not a redirect, for `hint_filter_verb`'s
    /// reason, and its mirror image: called only where the filter pane
    /// drops a key `Scope::Filters` does not resolve, so a `[keymap]` line
    /// binding `h` there wins over the hint by construction (#496), and the
    /// key is a verb when `Scope::Explorer` resolves it to one.
    pub(super) fn hint_explorer_verb(&mut self, pressed: crate::keymap::Key) {
        use crate::keymap::{ActionId, Scope};
        if let Some(action) = self.keymap.resolve(Scope::Explorer, pressed)
            && let Some(verb) = explorer_verb(action)
            && let Some(hint) = self.keymap.hint_for(action, verb, ActionId::ExplorerFocus)
        {
            self.report(&hint, false);
        }
    }

    /// Carry out one of the explorer's actions, with the after-care the
    /// other panes get, and say why when a step found nothing.
    ///
    /// Shared by the explorer's key dispatch and `return_to_chain_origin`,
    /// so a chain's step does and reports exactly what a pressed `n` does.
    pub(super) fn perform_on_explorer(&mut self, action: crate::keymap::ActionId) {
        // A step lands here whether it came from the user's key or from
        // `return_to_chain_origin`; either way, a `None` back means there
        // was nothing to step to, and the status row is the only way that
        // reaches the user — the key otherwise does nothing at all. `j`/`k`
        // and every other action that can also return `None` say nothing,
        // so this is gated on the action rather than on the result.
        let is_step = matches!(
            action,
            crate::keymap::ActionId::ExplorerHitNext | crate::keymap::ActionId::ExplorerHitPrev
        );
        if let Some(widget_action) = self.explorer.perform(action) {
            self.perform_widget_action(widget_action);
        } else if is_step {
            // "No matching file" is a claim about every file, and
            // it is false while the worker is still out (#158):
            // a chain's step arrives one line after
            // `refresh_scan` started it, when every mark is still
            // `Unknown`. Say what is true instead, and let the
            // redraw `drain_scan_results` asks for land the answer.
            // With no matcher there is no worker and the marks
            // stay `Unknown` for good, so that case keeps the
            // plain answer.
            let text = if self.explorer.has_search() {
                "no more matches"
            } else if self.filters.is_scanning() && self.explorer.any_unscanned() {
                "scanning…"
            } else {
                "no matching file"
            };
            self.report(text, false);
        }
        // Ordinary movement stays inside the window by design, but a page at
        // the edge of the middle third does not — see `window_holds`.
        self.ensure_window();
    }
}

/// What an explorer verb does, as the filter pane's hint says it, or
/// `None` for an explorer action that gets no hint there.
fn explorer_verb(action: crate::keymap::ActionId) -> Option<&'static str> {
    use crate::keymap::ActionId as A;
    Some(match action {
        A::ExplorerParent => "goes up a directory",
        A::ExplorerOpen => "opens the entry",
        _ => return None,
    })
}

/// What a filter-pane verb does, as the wrong-pane hint says it (#120 §9),
/// or `None` for a filter-pane action that is not one of the verbs — a
/// motion such as `j` gives no hint outside the pane.
fn filter_verb(action: crate::keymap::ActionId) -> Option<&'static str> {
    use crate::keymap::ActionId as A;
    Some(match action {
        A::FiltersInclude => "adds a filter",
        A::FiltersExclude => "adds an excluding filter",
        A::FiltersEdit => "changes the selected filter",
        A::FiltersDelete => "deletes the selected filter",
        A::FiltersContext => "toggles include and context",
        A::FiltersRequire => "adds a require row from the selected filter",
        A::FiltersProfile => "picks a profile for the set",
        A::FiltersSolo => "solos the set",
        A::FiltersEditorNew => "opens the filter editor",
        A::FiltersEditorOpen => "opens the selected filter in the filter editor",
        _ => return None,
    })
}
