//! The type `--type` gives one file (#518): what recon uses in place of
//! the file's name and magic bytes when it chooses views, colours, code
//! items and the CSV delimiter.

use crate::views::cycle::Head;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// The stem of the name a file with a given type acts as.
const STEM: &str = "stdin";

/// A file type from the command line. A value with a `/` is a MIME type;
/// every other value is an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenType {
    /// The name the file acts as: `stdin.json`. A MIME type gives one too,
    /// from the extension that is best known for it, because grammars and
    /// delimiters are found by name.
    name: PathBuf,
    /// The MIME type, when the value is one.
    mime: Option<&'static str>,
}

impl FromStr for GivenType {
    type Err = String;

    /// A MIME type must be one that a `mime =` row can match. An extension
    /// can be any, as the user can have a glob for it.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.contains('/') {
            let mime = crate::mime::known(text)
                .ok_or_else(|| format!("`{text}` is not a MIME type that recon gives a file"))?;
            let name = extension_of(mime).map_or_else(|| STEM.to_string(), named);
            return Ok(Self {
                name: name.into(),
                mime: Some(mime),
            });
        }
        let extension = text.strip_prefix('.').unwrap_or(text);
        if extension.is_empty() {
            return Err("a file type is an extension or a MIME type".to_string());
        }
        Ok(Self {
            name: named(extension).into(),
            mime: None,
        })
    }
}

/// `stdin.` and `extension`.
fn named(extension: &str) -> String {
    format!("{STEM}.{extension}")
}

/// The extension that stands for `mime`: the one its subtype spells, else
/// one whose grammar is the type's own, else the first. Plain text has
/// many extensions of other types (`.py`, `.c`), so it is always `txt`, and
/// an octet stream has none.
fn extension_of(mime: &'static str) -> Option<&'static str> {
    match mime {
        crate::mime::TEXT => return Some("txt"),
        crate::mime::OCTET_STREAM => return None,
        _ => {}
    }
    let candidates = || crate::mime::extensions(mime);
    let subtype = mime.split_once('/').map_or(mime, |(_, subtype)| subtype);
    let subtype = subtype.strip_prefix("x-").unwrap_or(subtype);
    candidates()
        .find(|extension| *extension == subtype)
        .or_else(|| {
            candidates().find(|extension| crate::syntax::speaks(Path::new(&named(extension)), mime))
        })
        .or_else(|| candidates().next())
}

impl GivenType {
    /// The name the file acts as, for a lookup by name.
    pub(crate) fn name(&self) -> &Path {
        &self.name
    }

    /// The name that a `glob` row is asked about. `None` for a MIME type,
    /// which names no file: only a `mime` row matches it.
    pub(crate) fn glob_name(&self) -> Option<&Path> {
        self.mime.is_none().then_some(self.name.as_path())
    }

    /// `real`, the file's own head, with the given MIME type. Whether the
    /// file is binary stays what its bytes say: no type makes them text.
    pub(crate) fn head(&self, real: Head) -> Head {
        Head {
            mime: Some(
                self.mime
                    .unwrap_or_else(|| crate::mime::of(&self.name, &[], real.binary)),
            ),
            ..real
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(text: &str) -> GivenType {
        text.parse().expect("a type")
    }

    #[test]
    fn a_dot_before_the_extension_does_not_count() {
        assert_eq!(given(".json"), given("json"));
        assert!(".".parse::<GivenType>().is_err());
        assert!("".parse::<GivenType>().is_err());
    }

    #[test]
    fn a_mime_type_acts_as_the_extension_best_known_for_it() {
        for (mime, name) in [
            ("application/json", "stdin.json"),
            ("text/x-rust", "stdin.rs"),
            ("text/markdown", "stdin.markdown"),
            ("text/tab-separated-values", "stdin.tsv"),
            ("application/x-perl", "stdin.pl"),
            ("text/plain", "stdin.txt"),
            ("application/octet-stream", "stdin"),
        ] {
            assert_eq!(given(mime).name(), Path::new(name), "{mime}");
        }
    }

    #[test]
    fn a_mime_type_that_no_file_has_is_refused() {
        let err = "text/nonsense".parse::<GivenType>().unwrap_err();
        assert_eq!(
            err,
            "`text/nonsense` is not a MIME type that recon gives a file"
        );
    }
}
