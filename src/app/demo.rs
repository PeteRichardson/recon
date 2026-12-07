//! The replay engine (#672): a tour runs act by act, and freezes at each
//! act boundary.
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
//! `dispatch_event`). At the boundary nothing runs until an act is begun;
//! the controls that do (#673) and the `--demo` start that precedes them
//! (#674) are not built yet, so the entry points below are gated to the
//! headless harness that calls them today.
//!
//! Design: `docs/specs/2026-12-07-guided-tours-design.md` — "Acts freeze;
//! the reader drives" and "A step is a command, not a key".

use super::App;
use super::AppState;
use super::prompt::{EMPTY_PATTERN, INVALID_PATTERN};
use crate::filter::Sense;
use crate::tours::Tour;
use std::time::{Duration, Instant};

/// The pause between two steps of one act: the pace a reader follows the
/// act at. Tuned for reading what a step did, not a typewriter effect —
/// the step lands, the pause is for reading it, then the next lands.
#[cfg(test)]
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
}

impl Player {
    /// A tour, frozen before its first act.
    #[cfg(test)]
    pub(super) fn start(tour: Tour) -> Self {
        Player {
            tour,
            act: 0,
            run: 0,
            pause: STEP_PAUSE,
            due: None,
        }
    }

    /// Begin the act the tour stands in: its first step is due a pause
    /// from now, at the pace a reader reads at.
    #[cfg(test)]
    pub(super) fn begin(&mut self) {
        self.due = Some(Instant::now() + self.pause);
    }

    /// Step to the next act, frozen before its first step. `false` at the
    /// last act, where the tour stays.
    #[cfg(test)]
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

    /// The act the tour stands in, 0-based.
    #[cfg(test)]
    pub(super) const fn act_index(&self) -> usize {
        self.act
    }

    /// How many acts the tour has.
    #[cfg(test)]
    pub(super) const fn act_count(&self) -> usize {
        self.tour.acts.len()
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
    /// The app is already showing the tour's file — materialising the
    /// tour's own sample data is the `--demo` start's job (#674).
    #[cfg(test)]
    pub(super) fn start_demo(&mut self, tour: Tour) {
        self.demo = Some(Player::start(tour));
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
            None => self.run_command(step),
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
}
