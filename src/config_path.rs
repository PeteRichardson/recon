//! The config path (#730): the ordered list of files and directories recon
//! reads its configuration from.

use std::path::{Path, PathBuf};

/// Where the config path comes from: the flags and variables, as clap
/// resolved them, and the two that locate the config home.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sources<'a> {
    /// `--config` or `RECON_CONFIG`: one file that is the whole path.
    pub config_file: Option<&'a std::path::Path>,
    /// `--config-path` or `RECON_CONFIG_PATH`.
    pub config_path: Option<&'a str>,
    /// `--filter-path` or `RECON_FILTER_PATH`, the old name, which appends.
    pub filter_path: Option<&'a str>,
    pub xdg_config_home: Option<&'a str>,
    pub home: Option<&'a str>,
}

/// The entries of the config path, in order.
#[must_use]
pub fn resolve(sources: &Sources<'_>) -> Vec<PathBuf> {
    let mut path = Vec::new();
    match (sources.config_file, sources.config_path) {
        (Some(file), _) => path.push(crate::config::expand_tilde(file, sources.home)),
        (None, Some(list)) => push_list(&mut path, list, sources.home),
        (None, None) => path.extend(crate::config::config_home_from(
            sources.xdg_config_home,
            sources.home,
        )),
    }
    if let Some(list) = sources.filter_path {
        push_list(&mut path, list, sources.home);
    }
    path
}

/// What one entry of the config path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry<'a> {
    /// A directory: its `config.toml`, then its set files.
    Dir(&'a Path),
    /// A file with a set file's name.
    SetFile(&'a Path),
    /// Any other file: a config file, whatever its name.
    ConfigFile(&'a Path),
}

impl<'a> Entry<'a> {
    /// The kind of `path`: a directory on the disk, else a file of the kind
    /// its name says. A path that is not there is a directory, which is
    /// skipped, unless its name ends in `.toml`: then it is a file, so that
    /// reading it names what is missing.
    #[must_use]
    pub fn of(path: &'a Path) -> Self {
        if path.is_dir() {
            return Self::Dir(path);
        }
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(crate::filtersets::is_set_file_name) {
            Self::SetFile(path)
        } else if path.exists()
            || path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        {
            Self::ConfigFile(path)
        } else {
            Self::Dir(path)
        }
    }
}

/// The file `S` saves a set to (#730): `filters.toml` in the first
/// directory on `path`, which need not be there yet. `None` when the path
/// has no directory: recon does not choose one for the user.
#[must_use]
pub fn save_path(path: &[PathBuf]) -> Option<PathBuf> {
    path.iter().find_map(|entry| match Entry::of(entry) {
        Entry::Dir(dir) => Some(dir.join(crate::filtersets::FILE)),
        _ => None,
    })
}

/// Add each entry of the colon-separated `list` to `path`. An empty entry
/// is skipped rather than read as the current directory, as `PATH` would:
/// a repository's files are read only when the user names its directory. A
/// leading `~` is expanded against `home`, since a shell does not reliably
/// expand one after a colon. An entry already on the path is not added
/// again, so it is read once, at its first position.
fn push_list(path: &mut Vec<PathBuf>, list: &str, home: Option<&str>) {
    for entry in std::env::split_paths(list) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        let entry = crate::config::expand_tilde(&entry, home);
        let key = crate::path::lexical_absolute(&entry);
        if path
            .iter()
            .any(|seen| crate::path::lexical_absolute(seen) == key)
        {
            continue;
        }
        path.push(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With nothing set, the path is the config home alone: the files
    /// recon read before #730.
    #[test]
    fn the_default_path_is_the_config_home() {
        let path = resolve(&Sources {
            home: Some("/h"),
            ..Sources::default()
        });
        assert_eq!(path, [PathBuf::from("/h/.config/recon")]);
        let path = resolve(&Sources {
            xdg_config_home: Some("/x"),
            home: Some("/h"),
            ..Sources::default()
        });
        assert_eq!(path, [PathBuf::from("/x/recon")]);
    }

    /// A value replaces the path, so the config home is read only when the
    /// value names it. Entries are read as the old filter path read them:
    /// `~` expanded, an empty entry skipped, a repeated entry once.
    #[test]
    fn a_config_path_value_replaces_the_path() {
        let path = resolve(&Sources {
            config_path: Some("~/team:/tmp/small.toml::~/team/"),
            home: Some("/h"),
            ..Sources::default()
        });
        assert_eq!(
            path,
            [PathBuf::from("/h/team"), PathBuf::from("/tmp/small.toml")]
        );
    }

    /// An empty value is a path with no entries: recon reads no config.
    #[test]
    fn an_empty_config_path_reads_nothing() {
        let path = resolve(&Sources {
            config_path: Some(""),
            home: Some("/h"),
            ..Sources::default()
        });
        assert!(path.is_empty(), "{path:?}");
    }

    /// `--config FILE` is the whole path (#691), even when
    /// `RECON_CONFIG_PATH` is set too.
    #[test]
    fn a_config_file_is_the_whole_path() {
        let path = resolve(&Sources {
            config_file: Some(std::path::Path::new("~/small.toml")),
            config_path: Some("/team"),
            home: Some("/h"),
            ..Sources::default()
        });
        assert_eq!(path, [PathBuf::from("/h/small.toml")]);
    }

    /// The old name appends to the path, as it always did; an entry that is
    /// on the path already is not read twice.
    #[test]
    fn the_filter_path_appends() {
        let path = resolve(&Sources {
            filter_path: Some("~/team:~/.config/recon"),
            home: Some("/h"),
            ..Sources::default()
        });
        assert_eq!(
            path,
            [PathBuf::from("/h/.config/recon"), PathBuf::from("/h/team")]
        );
        let path = resolve(&Sources {
            config_file: Some(std::path::Path::new("/s.toml")),
            filter_path: Some("/team"),
            ..Sources::default()
        });
        assert_eq!(path, [PathBuf::from("/s.toml"), PathBuf::from("/team")]);
    }

    /// A directory holds both kinds of file. A file entry's name says its
    /// kind: a set file's name, or else a config file, whatever its name
    /// (#691's `/tmp/recon-255.toml`).
    #[test]
    fn an_entry_is_a_directory_or_a_file_of_the_kind_its_name_says() {
        let dir = crate::fixtures::fixture_dir("config-path-kind");
        assert_eq!(Entry::of(&dir), Entry::Dir(&dir));
        for name in ["filters.toml", "team.filters.toml"] {
            let file = dir.join(name);
            assert_eq!(Entry::of(&file), Entry::SetFile(&file), "{name}");
        }
        for name in ["config.toml", "recon-255.toml", "oldfilters.toml"] {
            let file = dir.join(name);
            assert_eq!(Entry::of(&file), Entry::ConfigFile(&file), "{name}");
        }
    }

    /// An entry that is not there is a directory, unless its name is a
    /// TOML file's: a missing directory is skipped, as a shell skips a
    /// missing `PATH` entry, and the default config home of a new user is
    /// such a directory. A missing file is named when recon reads it.
    #[test]
    fn a_missing_entry_is_a_directory_unless_named_as_a_file() {
        let dir = crate::fixtures::fixture_dir("config-path-missing");
        let missing = dir.join("recon");
        assert_eq!(Entry::of(&missing), Entry::Dir(&missing));
        let file = dir.join("small.toml");
        assert_eq!(Entry::of(&file), Entry::ConfigFile(&file));
        let file = dir.join("team.filters.toml");
        assert_eq!(Entry::of(&file), Entry::SetFile(&file));
    }

    /// `S` writes `filters.toml` in the first directory on the path, even
    /// one that is not there yet; with no directory, nowhere.
    #[test]
    fn s_saves_to_the_first_directory_on_the_path() {
        let dir = crate::fixtures::fixture_dir("config-path-save");
        let small = dir.join("small.toml");
        std::fs::write(&small, "").unwrap();
        let first = dir.join("new");
        let path = [small.clone(), first.clone(), dir.clone()];
        assert_eq!(save_path(&path), Some(first.join("filters.toml")));
        assert_eq!(save_path(&[small]), None);
    }
}
