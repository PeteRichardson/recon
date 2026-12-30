//! How many lines of the lead comment above a code item a code filter
//! keeps (#783).

use std::fmt;
use std::str::FromStr;

/// How many comment lines of each lead comment a code filter keeps.
/// `Count(0)`, the default, keeps none. `All` keeps the whole lead, with
/// its attribute lines; `-1` is a short form of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentLines {
    Count(usize),
    All,
}

impl Default for CommentLines {
    fn default() -> Self {
        Self::Count(0)
    }
}

impl FromStr for CommentLines {
    type Err = String;

    /// `all` or `-1`, or a count of 0 or more.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim() {
            "all" | "-1" => Ok(Self::All),
            count => count.parse().map(Self::Count).map_err(|_| {
                format!("comment lines must be a count of 0 or more, or all: {text:?}")
            }),
        }
    }
}

/// `comment_lines = 2`, `= -1` or `= "all"` in `[view]`.
impl<'de> serde::Deserialize<'de> for CommentLines {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Written {
            Number(i64),
            Text(String),
        }
        match Written::deserialize(deserializer)? {
            Written::Number(number) => number.to_string(),
            Written::Text(text) => text,
        }
        .parse()
        .map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for CommentLines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count(count) => write!(f, "{count}"),
            Self::All => f.write_str("all"),
        }
    }
}

/// The count in force, and what the steps from it go back to: the
/// state behind `comments`, `global.comments.more`, `global.comments.less`
/// and `global.comments.toggle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommentSetting {
    now: CommentLines,
    /// What the toggle goes back to from 0: the last value that was not 0.
    last_on: CommentLines,
    /// What `less` goes to from `all`: the last count that was not 0.
    last_count: usize,
}

impl Default for CommentSetting {
    fn default() -> Self {
        Self {
            now: CommentLines::default(),
            last_on: CommentLines::Count(1),
            last_count: 1,
        }
    }
}

impl CommentSetting {
    pub(crate) fn now(self) -> CommentLines {
        self.now
    }

    pub(crate) fn set(&mut self, value: CommentLines) {
        self.now = value;
        match value {
            CommentLines::Count(0) => {}
            CommentLines::Count(count) => {
                self.last_on = value;
                self.last_count = count;
            }
            CommentLines::All => self.last_on = value,
        }
    }

    /// One more line. `all` is not on the scale, so it stays `all`.
    pub(crate) fn more(&mut self) {
        if let CommentLines::Count(count) = self.now {
            self.set(CommentLines::Count(count + 1));
        }
    }

    /// One line less, down to 0. From `all`, the last count that was not 0.
    pub(crate) fn less(&mut self) {
        match self.now {
            CommentLines::Count(count) => self.set(CommentLines::Count(count.saturating_sub(1))),
            CommentLines::All => self.set(CommentLines::Count(self.last_count)),
        }
    }

    /// To 0, or from 0 back to the last value that was not 0.
    pub(crate) fn toggle(&mut self) {
        if self.now == CommentLines::Count(0) {
            self.set(self.last_on);
        } else {
            self.now = CommentLines::Count(0);
        }
    }
}
