//! Which terminal the environment names, for the parts of recon that act
//! differently in one (#654).

/// Whether the terminal is iTerm2, from `TERM_PROGRAM` and `LC_TERMINAL`.
///
/// iTerm2 sets `TERM_PROGRAM=iTerm.app` and `LC_TERMINAL=iTerm2`. tmux
/// replaces `TERM_PROGRAM` but keeps `LC_TERMINAL`, and ssh can pass
/// `LC_TERMINAL` on, so either one is enough. The match is exact: these are
/// the values iTerm2 documents, and a terminal whose name only contains
/// `iTerm` must not get iTerm2's pictures or its status escapes.
#[must_use]
pub fn is_iterm2(term_program: Option<&str>, lc_terminal: Option<&str>) -> bool {
    term_program == Some("iTerm.app") || lc_terminal == Some("iTerm2")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value that only contains `iTerm` does not name iTerm2.
    #[test]
    fn only_the_values_iterm2_sets_name_it() {
        for (term_program, lc_terminal, expected) in [
            (Some("iTerm.app"), None, true),
            (None, Some("iTerm2"), true),
            (Some("tmux"), Some("iTerm2"), true),
            (Some("iTerm.app"), Some("iTerm2"), true),
            (None, None, false),
            (Some("Apple_Terminal"), None, false),
            (Some("rex"), None, false),
            (Some("iTerm"), None, false),
            (Some("iTerm2.app"), None, false),
            (None, Some("iTerm"), false),
            (None, Some("iTerm.app"), false),
            (Some(""), Some(""), false),
        ] {
            assert_eq!(
                is_iterm2(term_program, lc_terminal),
                expected,
                "{term_program:?}, {lc_terminal:?}"
            );
        }
    }
}
