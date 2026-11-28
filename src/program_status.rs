//! recon's status, in the form the terminal reads (#638, #641).
//!
//! Rex: OSC 7501, `ESC ] 7501 ; state=…:app=recon:msg=<base64> ESC \`. Each
//! report replaces the whole record. iTerm2: OSC 21337 for the session
//! status and OSC 9;4 for the progress bar. See ADR 0022.

use base64::Engine as _;

/// `[terminal] status` in `config.toml`: whether recon sends reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Setting {
    /// Send them when the terminal is Rex or iTerm2.
    #[default]
    Auto,
    /// Always send them: Rex's form when the terminal does not say what
    /// it is. For a Rex pane that does not say it is Rex, as inside tmux.
    On,
    /// Never send them.
    Off,
}

impl Setting {
    /// The terminal to send reports to, from what `TERM_PROGRAM` and
    /// `LC_TERMINAL` name, or none.
    #[must_use]
    pub fn terminal(
        self,
        term_program: Option<&str>,
        lc_terminal: Option<&str>,
    ) -> Option<Terminal> {
        let named = match term_program {
            Some("rex") => Some(Terminal::Rex),
            _ if crate::terminal_name::is_iterm2(term_program, lc_terminal) => {
                Some(Terminal::Iterm2)
            }
            _ => None,
        };
        match self {
            Self::Auto => named,
            Self::On => named.or(Some(Terminal::Rex)),
            Self::Off => None,
        }
    }
}

/// The longest `msg` Rex takes, in bytes before the base64. iTerm2 gives
/// no limit, so its `detail` is cut at the same length.
const MSG_MAX: usize = 2048;

/// What recon is doing, as one report says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Status {
    state: State,
    msg: String,
}

/// How far busy work has got, as a progress bar shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// The percentage done.
    Percent(u8),
    /// The work will end, but does not know when.
    Unknown,
    /// The work can go on for hours, as stdin that is open: no bar.
    Endless,
}

/// The `state` a report gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// Busy, with how far the work has got.
    Working(Progress),
    /// Long work that ended, with a result the user has not seen yet.
    Done,
}

impl Status {
    /// At rest, showing what `msg` says.
    pub(crate) fn idle(msg: impl Into<String>) -> Self {
        Self {
            state: State::Idle,
            msg: msg.into(),
        }
    }

    /// Busy with what `msg` says, `progress` percent of the way.
    pub(crate) fn working(msg: impl Into<String>, progress: Option<u8>) -> Self {
        Self {
            state: State::Working(progress.map_or(Progress::Unknown, Progress::Percent)),
            msg: msg.into(),
        }
    }

    /// Busy with what `msg` says, with no end in sight (#641).
    pub(crate) fn endless(msg: impl Into<String>) -> Self {
        Self {
            state: State::Working(Progress::Endless),
            msg: msg.into(),
        }
    }

    /// Long work that ended, with the result that `msg` gives (#640).
    pub(crate) fn done(msg: impl Into<String>) -> Self {
        Self {
            state: State::Done,
            msg: msg.into(),
        }
    }
}

/// `count` in at most four characters: exact below 10,000, then whole
/// thousands, then millions. Rounded down.
pub(crate) fn short_count(count: usize) -> String {
    match count {
        0..10_000 => count.to_string(),
        10_000..1_000_000 => format!("{}k", count / 1_000),
        1_000_000..10_000_000 => {
            format!("{}.{}M", count / 1_000_000, count / 100_000 % 10)
        }
        _ => format!("{}M", count / 1_000_000),
    }
}

/// The dot iTerm2 shows on the tab while recon is busy: the orange of
/// iTerm2's own `Working` example.
const WORKING_DOT: &str = "#ffa500";

/// The dot iTerm2 shows on the tab for long work that ended.
const DONE_DOT: &str = "#33cc33";

/// The terminal the reports go to, which sets their form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    /// Rex: OSC 7501, the Program Status Protocol.
    Rex,
    /// iTerm2: OSC 21337 for the session status, OSC 9;4 for the bar
    /// (#641).
    Iterm2,
}

impl Terminal {
    /// The report that removes recon's status: sent as recon gives the
    /// terminal back.
    #[must_use]
    pub fn clear(self) -> &'static [u8] {
        match self {
            // No `id`, so it removes every record of the pane: recon sends
            // only the one, and a program run from recon has its own pane.
            Self::Rex => b"\x1b]7501;state=clear\x1b\\",
            // iTerm2 does not say what it does with a status when the
            // program exits, so each field that `encode` sets is emptied,
            // and the bar stops.
            Self::Iterm2 => b"\x1b]21337;status=;indicator=;detail=\x1b\\\x1b]9;4;0\x1b\\",
        }
    }

    /// The bytes of one report.
    pub(crate) fn encode(self, status: &Status) -> Vec<u8> {
        let text = message(&status.msg);
        match self {
            Self::Rex => {
                let msg = base64::engine::general_purpose::STANDARD.encode(text);
                let state = match status.state {
                    State::Idle => "idle".to_string(),
                    State::Working(Progress::Percent(percent)) => {
                        format!("working:progress={}", percent.min(100))
                    }
                    State::Working(_) => "working".to_string(),
                    State::Done => "done".to_string(),
                };
                format!("\x1b]7501;state={state}:app=recon:msg={msg}\x1b\\").into_bytes()
            }
            Self::Iterm2 => {
                let (name, dot) = match status.state {
                    State::Idle => ("Idle", ""),
                    State::Working(_) => ("Working", WORKING_DOT),
                    State::Done => ("Done", DONE_DOT),
                };
                // OSC 9;4 states: 1 with a percent, 3 moves, 0 stops.
                let bar: std::borrow::Cow<'static, str> = match status.state {
                    State::Working(Progress::Percent(percent)) => {
                        format!("1;{}", percent.min(100)).into()
                    }
                    State::Working(Progress::Unknown) => "3".into(),
                    _ => "0".into(),
                };
                let text = text.replace(';', ",");
                format!(
                    "\x1b]21337;status={name};indicator={dot};detail={text}\x1b\\\x1b]9;4;{bar}\x1b\\"
                )
                .into_bytes()
            }
        }
    }
}

/// `msg` as a report may carry it: control characters as spaces, cut to
/// `MSG_MAX` bytes on a character boundary.
fn message(msg: &str) -> String {
    // `char::is_control` is the spec's set: U+0000–U+001F, U+007F and
    // U+0080–U+009F.
    let mut text: String = msg
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // `floor_char_boundary` by hand: it is newer than the MSRV.
    let mut end = text.len().min(MSG_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes iTerm2 gets for one report: the session status, then
    /// the bar.
    fn iterm2(status: &str, dot: &str, detail: &str, bar: &str) -> Vec<u8> {
        format!(
            "\x1b]21337;status={status};indicator={dot};detail={detail}\x1b\\\x1b]9;4;{bar}\x1b\\"
        )
        .into_bytes()
    }

    #[test]
    fn an_idle_report_names_recon_and_carries_the_message_in_base64() {
        let report = Terminal::Rex.encode(&Status::idle("app.log"));
        // "app.log" in standard base64 is "YXBwLmxvZw==".
        assert_eq!(
            report,
            b"\x1b]7501;state=idle:app=recon:msg=YXBwLmxvZw==\x1b\\"
        );
    }

    /// iTerm2 shows `status` under the tab title and `detail` in its
    /// Session Status tool. Idle has no dot: a dot shows only when
    /// something happens. No bar.
    #[test]
    fn an_iterm2_idle_report_has_no_dot_and_no_bar() {
        assert_eq!(
            Terminal::Iterm2.encode(&Status::idle("app.log · 40 lines")),
            iterm2("Idle", "", "app.log · 40 lines", "0")
        );
    }

    /// Busy work has the orange dot that iTerm2's own example gives
    /// `Working`. A filter pass knows how far it has got, so its bar is
    /// state 1 with the percent.
    #[test]
    fn an_iterm2_working_report_with_a_percent_has_an_orange_dot_and_a_bar() {
        assert_eq!(
            Terminal::Iterm2.encode(&Status::working("filtering app.log", Some(37))),
            iterm2("Working", "#ffa500", "filtering app.log", "1;37")
        );
    }

    /// Busy work that does not know how far it has got animates the bar
    /// (state 3). Work with no end, as stdin that is open, has no bar: it
    /// can stay open for hours, and a bar that moves for hours says
    /// nothing.
    #[test]
    fn an_iterm2_bar_is_indeterminate_for_work_with_no_percent_and_off_for_endless_work() {
        assert_eq!(
            Terminal::Iterm2.encode(&Status::working("loading b.txt", None)),
            iterm2("Working", "#ffa500", "loading b.txt", "3")
        );
        assert_eq!(
            Terminal::Iterm2.encode(&Status::endless("reading stdin")),
            iterm2("Working", "#ffa500", "reading stdin", "0")
        );
    }

    /// Rex has no bar, so endless work is plain `working` there.
    #[test]
    fn a_rex_report_for_endless_work_is_plain_working() {
        // "load" in standard base64.
        assert_eq!(
            Terminal::Rex.encode(&Status::endless("load")),
            b"\x1b]7501;state=working:app=recon:msg=bG9hZA==\x1b\\"
        );
    }

    /// Work that ended has a green dot until the next key.
    #[test]
    fn an_iterm2_done_report_has_a_green_dot_and_no_bar() {
        assert_eq!(
            Terminal::Iterm2.encode(&Status::done("loaded b.txt: 1 line")),
            iterm2("Done", "#33cc33", "loaded b.txt: 1 line", "0")
        );
    }

    /// OSC 21337 separates its fields with `;`, and iTerm2 says nothing on
    /// how to escape one. A file name can hold one, and it would end
    /// `detail` early, so it becomes `,`. A control character could end
    /// the sequence, so it becomes a space, as for Rex.
    #[test]
    fn an_iterm2_detail_has_no_semicolon_and_no_control_character() {
        assert_eq!(
            Terminal::Iterm2.encode(&Status::idle("a;b\x07c\x1bd")),
            iterm2("Idle", "", "a,b c d", "0")
        );
    }

    /// iTerm2 does not say what it does with a status when the program
    /// exits, so recon empties each field it sets, and stops the bar.
    #[test]
    fn each_terminal_has_its_clear() {
        assert_eq!(Terminal::Rex.clear(), b"\x1b]7501;state=clear\x1b\\");
        assert_eq!(
            Terminal::Iterm2.clear(),
            b"\x1b]21337;status=;indicator=;detail=\x1b\\\x1b]9;4;0\x1b\\"
        );
    }

    /// Busy work names its state, and a percentage when it has one. With
    /// no `progress`, Rex shows the work as busy with no end in sight.
    #[test]
    fn a_working_report_carries_progress_only_when_it_has_some() {
        // "load" and "pass" in standard base64.
        assert_eq!(
            Terminal::Rex.encode(&Status::working("load", None)),
            b"\x1b]7501;state=working:app=recon:msg=bG9hZA==\x1b\\"
        );
        assert_eq!(
            Terminal::Rex.encode(&Status::working("pass", Some(37))),
            b"\x1b]7501;state=working:progress=37:app=recon:msg=cGFzcw==\x1b\\"
        );
    }

    /// Work that ended names its state and carries its result.
    #[test]
    fn a_done_report_carries_the_result() {
        // "load" in standard base64.
        assert_eq!(
            Terminal::Rex.encode(&Status::done("load")),
            b"\x1b]7501;state=done:app=recon:msg=bG9hZA==\x1b\\"
        );
    }

    /// A decoded `msg` with a control character makes Rex drop the whole
    /// report. A file name can hold a newline or a tab.
    #[test]
    fn control_characters_in_the_message_become_spaces() {
        let report = Terminal::Rex.encode(&Status::idle("a\nb\tc\u{7f}d\u{85}e"));
        // "a b c d e" in standard base64.
        assert_eq!(
            report,
            b"\x1b]7501;state=idle:app=recon:msg=YSBiIGMgZCBl\x1b\\"
        );
    }

    /// Rex drops a report whose `msg` decodes to more than 2048 bytes.
    /// `é` is two bytes, so 1025 of them cut at 1024: 2048 bytes, and never
    /// half a character.
    #[test]
    fn a_long_message_is_cut_to_2048_bytes_on_a_character_boundary() {
        let report =
            String::from_utf8(Terminal::Rex.encode(&Status::idle("é".repeat(1025)))).unwrap();
        let msg = report
            .strip_prefix("\x1b]7501;state=idle:app=recon:msg=")
            .and_then(|rest| rest.strip_suffix("\x1b\\"))
            .expect("one idle report");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(msg)
            .unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), "é".repeat(1024));
    }

    /// Rex sets `TERM_PROGRAM=rex`; iTerm2 sets `TERM_PROGRAM=iTerm.app`,
    /// and `LC_TERMINAL=iTerm2`, which ssh can pass on. Another terminal
    /// could show the bytes, or do something else with an OSC it does not
    /// know, so `auto` stays quiet there. `on` sends Rex's form to a
    /// terminal that does not say what it is, as in tmux (#641).
    #[test]
    fn auto_reports_in_rex_and_iterm2_and_on_and_off_ignore_the_terminal() {
        let rex = Some(Terminal::Rex);
        let iterm2 = Some(Terminal::Iterm2);
        for (setting, term_program, lc_terminal, expected) in [
            (Setting::Auto, Some("rex"), None, rex),
            (Setting::Auto, Some("iTerm.app"), None, iterm2),
            (Setting::Auto, None, Some("iTerm2"), iterm2),
            (Setting::Auto, Some("tmux"), Some("iTerm2"), iterm2),
            (Setting::Auto, Some("Apple_Terminal"), None, None),
            (Setting::Auto, None, None, None),
            (Setting::On, None, None, rex),
            (Setting::On, Some("iTerm.app"), None, iterm2),
            (Setting::Off, Some("rex"), None, None),
            (Setting::Off, None, Some("iTerm2"), None),
        ] {
            assert_eq!(
                setting.terminal(term_program, lc_terminal),
                expected,
                "{setting:?} in {term_program:?}, {lc_terminal:?}"
            );
        }
    }

    /// A count must fit beside a name in the Activity popup. Rounded down,
    /// so a count never says more lines than there are.
    #[test]
    fn a_short_count_keeps_four_digits_and_rounds_down_past_them() {
        for (count, text) in [
            (0, "0"),
            (1204, "1204"),
            (9999, "9999"),
            (10_000, "10k"),
            (88_765, "88k"),
            (999_999, "999k"),
            (1_000_000, "1.0M"),
            (1_299_999, "1.2M"),
            (12_345_678, "12M"),
        ] {
            assert_eq!(short_count(count), text, "{count}");
        }
    }
}
