//! The replay engine (#672), the reader controls (#673) and the `--demo`
//! start that puts a tour on the screen (#674): a tour runs act by act,
//! freezes at each act boundary, and the reader moves through it with the
//! three demo keys — next, back, quit.
//!
//! A step is a command, not a key: every step goes to `run_command`, the
//! palette's own entry, so an action name runs the way the palette runs
//! it, and a step with text (`filters.include ERROR`) commits the prompt's
//! value directly — no keystrokes are synthesised, so a reader's keymap
//! and the focused pane cannot re-script the tour.
//!
//! The run advances one step at a time: `demo_tick`, on the render loop's
//! wake, runs the step whose pause has elapsed, and a key during a run
//! skips to the end of the act (`demo_skip_to_end_of_act`, taken in
//! `dispatch_event`). At the boundary the controls take the key (#673):
//! `global.demo.next` runs the next act, `global.demo.prev`
//! rebuilds the state before it by replay, and `global.demo.quit` ends
//! the session emitting nothing. A step that would leave the tour — the
//! reader's editor, another app, the clipboard, a tail on a file that
//! grows — is refused at load (#674).
//!
//! An act can ask instead of run (#685): the player freezes at it and
//! waits while the reader's keys go to the normal dispatch, and the act is
//! done when every `expect` entry's effect holds — state, not keystrokes.
//! The next control is the act's skip, running its own steps for the
//! reader.
//!
//! Design: `docs/specs/2026-12-07-guided-tours-design.md` — "Acts freeze;
//! the reader drives", "Interactive acts: the reader types", "Going back is
//! a replay, not a snapshot", "A step is a command, not a key" and "A tour
//! is self-contained".

use super::App;
use super::AppState;
use super::loading::Landing;
use super::prompt::{EMPTY_PATTERN, INVALID_PATTERN};
use crate::document::Mode;
use crate::filter::Sense;
use crate::tours::Tour;
use crate::views::Extent;
use crate::widgets::Focus;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The pause between two steps of one act: the pace a reader follows the
/// act at. Tuned for reading what a step did, not a typewriter effect —
/// the step lands, the pause is for reading it, then the next lands. A
/// second is slow enough to read a filter commit and short enough that a
/// four-act tour is not a wait.
///
/// The headless harness sets it to zero to read at the pace of its
/// assertions (#672).
pub(super) const STEP_PAUSE: Duration = Duration::from_millis(1_000);

/// Where a tour run has got to: which act it stands in, how far into it,
/// and when the act's next step is due.
#[derive(Debug)]
pub(super) struct Player {
    tour: Tour,
    /// The act the tour stands in, 0-based.
    act: usize,
    /// Steps of the current act already run. Equal to the act's step
    /// count when the tour stands at the act's boundary.
    run: usize,
    /// The pause between two steps of one act (#672). The harness sets it
    /// to zero to read at the pace of its assertions.
    pub(super) pause: Duration,
    /// When the act's next step is due, while an act is mid-run. `None`
    /// when the tour is frozen: before its first act, or at an act's
    /// boundary, where nothing runs until an act is begun.
    due: Option<Instant>,
    /// Where the reader stood when the tour started, so the step back can
    /// put it back (#673): the focused pane, the document mode, and the
    /// file the tour shows. The tour's steps move all three, and a replay
    /// starts from these, not from wherever the run left them.
    start_focus: Focus,
    start_mode: Mode,
    start_file: PathBuf,
}

impl Player {
    /// A tour, frozen before its first act. The starting state — focus,
    /// mode, file — is a placeholder here: `App::start_demo`, the only
    /// caller, replaces all three with what the app actually holds.
    pub(super) fn start(tour: Tour) -> Self {
        Player {
            tour,
            act: 0,
            run: 0,
            pause: STEP_PAUSE,
            due: None,
            start_focus: Focus::default(),
            start_mode: Mode::default(),
            start_file: PathBuf::new(),
        }
    }

    /// Begin the act the tour stands in: its first step is due a pause
    /// from now, at the pace a reader reads at.
    pub(super) fn begin(&mut self) {
        self.due = Some(Instant::now() + self.pause);
    }

    /// Step to the next act, frozen before its first step. `false` at the
    /// last act, where the tour stays.
    pub(super) fn next_act(&mut self) -> bool {
        if self.act + 1 < self.tour.acts.len() {
            self.act += 1;
            self.run = 0;
            self.due = None;
            true
        } else {
            false
        }
    }

    /// Stand at act `act`, frozen before its first step.
    fn stand_at(&mut self, act: usize) {
        self.act = act;
        self.run = 0;
        self.due = None;
    }

    /// The act the tour stands in, 0-based.
    pub(super) const fn act_index(&self) -> usize {
        self.act
    }

    /// The act the tour stands in, 1-based: what the status row counts.
    pub(super) const fn act_number(&self) -> usize {
        self.act + 1
    }

    /// How many acts the tour has.
    pub(super) const fn act_count(&self) -> usize {
        self.tour.acts.len()
    }

    /// The tour's name, as the status row shows it.
    pub(super) fn name(&self) -> &str {
        &self.tour.name
    }

    /// The caption of the act the tour stands in: what the status row
    /// draws while the tour is frozen.
    pub(super) fn caption(&self) -> Option<&str> {
        self.tour.acts.get(self.act).map(|act| act.caption.as_str())
    }

    /// Whether the act the tour stands in is one the reader types (#685):
    /// it carries an `ask`, the player never runs its steps for the act to
    /// happen — the reader's keys are the act — and the steps are only the
    /// skip key's fallback.
    pub(super) fn is_interactive(&self) -> bool {
        self.tour
            .acts
            .get(self.act)
            .is_some_and(|act| act.ask.is_some())
    }

    /// The act's ask text: what the reader is told to type, in place of
    /// the frozen caption while the act waits (#685).
    pub(super) fn ask(&self) -> Option<&str> {
        self.tour
            .acts
            .get(self.act)
            .and_then(|act| act.ask.as_deref())
    }

    /// The act's expect entries: the commands whose effect must hold
    /// before the act is done (#685).
    pub(super) fn expect_entries(&self) -> &[String] {
        self.tour
            .acts
            .get(self.act)
            .map_or(&[], |act| act.expect.as_slice())
    }

    /// The next act's words for the frozen row's preview (#683): its keys
    /// when it carries them, its caption when it does not, and `None` at
    /// the last act, where there is no next.
    pub(super) fn next_act_preview(&self) -> Option<&str> {
        let next = self.tour.acts.get(self.act + 1)?;
        match next.keys.as_deref() {
            Some(keys) if !keys.trim().is_empty() => Some(keys),
            _ => Some(next.caption.as_str()),
        }
    }

    /// Whether an act is mid-run: a key now skips to the end of it (#672).
    pub(super) const fn is_running(&self) -> bool {
        self.due.is_some()
    }

    /// Whether the current act has run every step: the tour stands at its
    /// boundary, whatever `due` says. A tour with no such act — which the
    /// loader refuses — counts as done rather than panicking.
    pub(super) fn act_done(&self) -> bool {
        self.tour
            .acts
            .get(self.act)
            .is_none_or(|act| self.run >= act.steps.len())
    }

    /// Freeze at the boundary: no step is due until `begin` arms the next.
    pub(super) fn freeze(&mut self) {
        self.due = None;
    }

    /// Halt the act where it stands: every step still to run is marked
    /// run, and the tour freezes at the boundary. A refused step stops the
    /// act (#672): the steps after it would run on top of the state the
    /// refusal left broken.
    fn halt(&mut self) {
        if let Some(act) = self.tour.acts.get(self.act) {
            self.run = act.steps.len();
        }
        self.due = None;
    }

    /// The act's next step when its pause has elapsed, re-arming the
    /// pause for the step after. `None` when the act is not due or has run
    /// out; the last step leaves the tour frozen at its boundary.
    fn due_step(&mut self, now: Instant) -> Option<String> {
        if self.due.is_none_or(|due| now < due) {
            return None;
        }
        let step = self.next_step();
        self.due = (!self.act_done()).then(|| now + self.pause);
        step
    }

    /// The next step of the current act the tour has not run, marked run.
    /// `None` when the act has run every step, or when there is no such
    /// act — which the loader refuses.
    fn next_step(&mut self) -> Option<String> {
        let act = self.tour.acts.get(self.act)?;
        let step = act.steps.get(self.run).cloned()?;
        self.run += 1;
        Some(step)
    }
}

impl App<'_> {
    /// The tour being replayed, when demo mode is on (#672).
    #[cfg(test)]
    pub(super) fn demo(&self) -> Option<&Player> {
        self.demo.as_ref()
    }

    #[cfg(test)]
    pub(super) fn demo_mut(&mut self) -> Option<&mut Player> {
        self.demo.as_mut()
    }

    /// Start a tour: the player takes it, frozen before its first act.
    /// The app is already showing the tour's file — `App::new` opens it
    /// after `startup::start` wrote the tour's own sample data to a
    /// temporary directory (#674) — and the focus, mode and file it holds
    /// are what a step back restores (#673).
    pub(super) fn start_demo(&mut self, tour: Tour) {
        let mut player = Player::start(tour);
        player.start_focus = self.focus;
        player.start_mode = self.document.mode();
        player.start_file = self.view.filename().to_path_buf();
        self.demo = Some(player);
    }

    /// `global.demo.next` (#673): one key runs the next act. A tour that
    /// has not run its current act yet begins it; one frozen at a
    /// boundary steps to the next act and begins that. The last act's
    /// boundary keeps the tour where it stands.
    ///
    /// At an act the reader types that has not finished, the same key is
    /// the act's skip (#685): the act's own steps run for the reader, at
    /// once, and the tour freezes at the boundary.
    pub(super) fn demo_next(&mut self) {
        if self.demo_awaiting_reader() {
            self.demo_skip_to_end_of_act();
            return;
        }
        let Some(player) = self.demo.as_mut() else {
            return;
        };
        if player.act_done() && !player.next_act() {
            return;
        }
        if player.is_interactive() {
            // The next act is one the reader types: arriving stands at it
            // asking, and the reader's keys are the act — there is no run
            // to begin (#685).
            return;
        }
        player.begin();
    }

    /// Run one demo control the keymap resolved (#673): next, back, or
    /// quit. At an act the reader types, next is the act's skip —
    /// `demo_next` decides which it is (#685).
    pub(super) fn run_demo_control(&mut self, action: crate::keymap::ActionId) {
        self.dispatched = Some(action);
        match action {
            crate::keymap::ActionId::DemoNext => self.demo_next(),
            crate::keymap::ActionId::DemoPrev => self.demo_prev(),
            // Leave the session the way `Q` does: a quit that emits
            // nothing, whatever `--emit` asked for (#673).
            crate::keymap::ActionId::DemoQuit => {
                self.state = super::AppState::Quit { emit: false };
            }
            _ => {}
        }
    }

    /// Whether the tour stands at an act the reader types and has not
    /// finished yet (#685): the act asks, and its expect does not hold.
    pub(super) fn demo_awaiting_reader(&self) -> bool {
        self.demo
            .as_ref()
            .is_some_and(|player| player.is_interactive() && !player.act_done())
    }

    /// Whether one `expect` entry holds (#685): an enabled scratch filter
    /// of the command's sense carrying the command's pattern. State, not
    /// keystrokes — the design's "Verify state, not keystrokes": the act
    /// accepts any route to the same result, so a rebind or the palette's
    /// own `exclude` completes it like the tour's `f x` does.
    pub(super) fn expect_holds(&self, expect: &str) -> bool {
        let (name, argument) = expect
            .split_once(char::is_whitespace)
            .map_or((expect, ""), |(name, rest)| (name, rest.trim()));
        let Some(command) = crate::commands::find(crate::commands::catalog(), name) else {
            return false;
        };
        let Some(sense) = crate::tours::filter_sense(command.action()) else {
            return false;
        };
        self.filters.filters_in(0).any(|(_, filter)| {
            filter.enabled && filter.sense == sense && filter.predicate.display() == argument
        })
    }

    /// After the reader's key (#685): the act the tour stands in is done
    /// when every `expect` entry's effect holds. The act freezes at its
    /// boundary, and the status row falls back to the caption — the act's
    /// words in the result tense, the signal that the reader made it
    /// happen.
    pub(super) fn demo_check_completion(&mut self) {
        if !self.demo_awaiting_reader() {
            return;
        }
        let all_hold = {
            let player = self.demo.as_ref().expect("a demo");
            player
                .expect_entries()
                .iter()
                .all(|entry| self.expect_holds(entry))
        };
        if all_hold && let Some(player) = self.demo.as_mut() {
            player.halt();
        }
    }

    /// `global.demo.prev` (#673): one key back rebuilds the state before
    /// the act the tour stands in. There are no snapshots: the demo state
    /// is reset — the scratch filters cleared, the tour's file re-read,
    /// the focus, mode and file put back to where the tour started — and
    /// the steps of every act before the target run again, at once. Tours
    /// are small and the run is instant, so a replay cannot desynchronise
    /// from the script the way a snapshot can.
    pub(super) fn demo_prev(&mut self) {
        let target = self
            .demo
            .as_ref()
            .map_or(0, |player| player.act_index().saturating_sub(1));
        self.reset_demo_state();
        for act in 0..target {
            self.demo.as_mut().expect("a demo").stand_at(act);
            while let Some(step) = self.demo.as_mut().and_then(Player::next_step) {
                if let Err(message) = self.run_demo_step(&step) {
                    // The same refusal a forward run reports: the act
                    // halts where it stands, and the acts after it run
                    // on the state the refusal left, exactly as they
                    // would have from the forward keys.
                    self.halt_demo_act(&message);
                    break;
                }
            }
        }
        self.demo.as_mut().expect("a demo").stand_at(target);
    }

    /// The demo state back to where the tour started (#673): the scratch
    /// filters cleared, the tour's file re-read, and the focus, mode and
    /// file restored. A step back calls this before it replays; the
    /// replay's steps then land on the state the first run began from.
    fn reset_demo_state(&mut self) {
        let Some(player) = self.demo.as_ref() else {
            return;
        };
        let (focus, mode, file) = (
            player.start_focus,
            player.start_mode,
            player.start_file.clone(),
        );
        // The tour's steps put their filters in the scratch set, so this
        // is where a run's filters live; a replay over them would stack.
        self.filters.clear_scratch();
        // The mode rides along with the document the reload builds, so it
        // is set before the reload, not after: hide mode armed by an act
        // must not survive into the replayed acts.
        self.set_mode(mode);
        self.open_view(&file, Extent::Full, Landing::Top);
        self.focus = focus;
    }

    /// One replay tick: when an act is mid-run and its pause has elapsed,
    /// run the next step. `true` when a step ran, so the loop draws it.
    pub(super) fn demo_tick(&mut self) -> bool {
        if !self.demo_runs_now() {
            return false;
        }
        let now = Instant::now();
        let Some(step) = self.demo.as_mut().and_then(|player| player.due_step(now)) else {
            return false;
        };
        if let Err(message) = self.run_demo_step(&step) {
            self.halt_demo_act(&message);
        }
        true
    }

    /// Whether the tour's clock runs: only in a plain running session.
    /// A step that is due while `q` finishes the work `--emit` needs would
    /// change what is emitted (#351, #352), and no step runs behind the
    /// warnings panel, a prompt or the filter editor either — each of
    /// those owns the screen until the reader puts it away.
    fn demo_runs_now(&self) -> bool {
        matches!(self.state, AppState::Running)
            && !self.warnings_open
            && self.prompt.is_none()
            && self.filter_editor.is_none()
    }

    /// Skip to the end of the act: every step still to run, at once, and
    /// the tour frozen at the boundary. A key during a run asks for this
    /// (#672): the act's steps all happen, and the screen stops where the
    /// pace would have stopped it.
    pub(super) fn demo_skip_to_end_of_act(&mut self) {
        while let Some(step) = self.demo.as_mut().and_then(Player::next_step) {
            if let Err(message) = self.run_demo_step(&step) {
                self.halt_demo_act(&message);
                return;
            }
        }
        if let Some(player) = self.demo.as_mut() {
            player.freeze();
        }
    }

    /// Report a refused step on the status row as the palette reports one,
    /// and halt the act where it stands. The loader has refused the steps
    /// that cannot run at all, but a pattern or a line number is only
    /// known good against the file on screen; the steps after a refusal
    /// would run on top of the state it left broken, and each later error
    /// would overwrite the first — the one the reader needs.
    fn halt_demo_act(&mut self, message: &str) {
        self.report(message, true);
        if let Some(player) = self.demo.as_mut() {
            player.halt();
        }
    }

    /// Run one step: `Err` is what the palette would have shown for the
    /// line it refused.
    fn run_demo_step(&mut self, step: &str) -> Result<(), String> {
        match self.filter_step(step) {
            Some((_, "")) => Err(EMPTY_PATTERN.to_string()),
            Some((sense, pattern)) => self
                .add_filter_as(pattern, sense)
                .map_err(|_| INVALID_PATTERN.to_string()),
            None => match self.search_step(step) {
                Some("") => Err(EMPTY_PATTERN.to_string()),
                Some(pattern) => self
                    .apply_search(pattern)
                    .map_err(|_| INVALID_PATTERN.to_string()),
                None => self.run_command(step),
            },
        }
    }

    /// A step that names one of the add-a-filter actions with its pattern
    /// as text (`filters.include ERROR`): the prompt's value committed
    /// directly, as the design fixes, instead of the prompt opened the way
    /// the action's key opens it. The loader refuses these steps without
    /// a pattern for the same reason; an empty one here is refused as the
    /// palette refuses it. `None` for every other step, which the
    /// palette's entry runs as typed — the short names (`include ERROR`)
    /// are already its own commands.
    fn filter_step<'s>(&self, step: &'s str) -> Option<(Sense, &'s str)> {
        let (name, argument) = step
            .split_once(char::is_whitespace)
            .map_or((step, ""), |(name, rest)| (name, rest.trim()));
        let command = crate::commands::find(crate::commands::catalog(), name)?;
        let sense = crate::tours::filter_sense(command.action())?;
        Some((sense, argument))
    }

    /// A step that names `global.search` with its pattern as text
    /// (`global.search timed out`, #675): the search committed directly,
    /// as the design's "a step is a command, not a key" fixes, instead of
    /// the `/` prompt opened the way the action's key opens it. The loader
    /// refuses these steps without a pattern for the same reason. `None`
    /// for every other step.
    fn search_step<'s>(&self, step: &'s str) -> Option<&'s str> {
        use crate::keymap::ActionId;
        let (name, argument) = step
            .split_once(char::is_whitespace)
            .map_or((step, ""), |(name, rest)| (name, rest.trim()));
        let command = crate::commands::find(crate::commands::catalog(), name)?;
        (command.action() == Some(ActionId::GlobalSearch)).then_some(argument)
    }
}
