//! The config path (#730): `--config-path` / `RECON_CONFIG_PATH` name the
//! files and directories recon reads its configuration from, in order.
//! Each test's config home holds a `config.toml` and a `filters.toml` that
//! are not valid TOML, so a run that reads the config home fails.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A broken config home, under `target/`, named after the test so parallel
/// tests never share one. Returns the home and the directory beside it.
fn fixture(name: &str) -> (PathBuf, PathBuf) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-fixtures-config-path")
        .join(name);
    fs::remove_dir_all(&dir).ok();
    let home = dir.join("home");
    fs::create_dir_all(home.join("recon")).expect("create config dir");
    fs::write(home.join("recon/config.toml"), "[keymap\n").expect("write config.toml");
    fs::write(home.join("recon/filters.toml"), "[[set\n").expect("write filters.toml");
    (home, dir)
}

fn write(path: &Path, text: &str) -> String {
    fs::create_dir_all(path.parent().unwrap()).expect("create dir");
    fs::write(path, text).expect("write file");
    path.to_str().unwrap().to_string()
}

/// A clean environment, for the reason `tests/print_commands.rs` gives.
fn recon(home: &Path, envs: &[(&str, &str)], args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon"))
        .args(args)
        .env_clear()
        .envs(
            ["PATH", "HOME"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .env("XDG_CONFIG_HOME", home)
        .envs(envs.iter().copied())
        .output()
        .expect("run recon")
}

fn stdout(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// #691: `--config small.toml` is the whole path. The set files in the
/// config directory are not read, so a broken one does not stop the start.
#[test]
fn a_config_file_reads_no_file_in_the_config_directory() {
    let (home, dir) = fixture("small");
    let small = write(&dir.join("small.toml"), "[keymap]\n'global.help' = 'F1'\n");
    let out = recon(&home, &[], &["--config", &small, "--print-keymap"]);
    assert!(stdout(&out).contains("'global.help' = 'F1'"));
}

/// A value replaces the default path: the config home is not read.
#[test]
fn the_config_path_replaces_the_config_home() {
    let (home, dir) = fixture("replace");
    let team = dir.join("team");
    write(
        &team.join("config.toml"),
        "[keymap]\n'global.help' = 'F1'\n",
    );
    for (envs, args) in [
        (vec![("RECON_CONFIG_PATH", team.to_str().unwrap())], vec![]),
        (vec![], vec!["--config-path", team.to_str().unwrap()]),
    ] {
        let mut args = args;
        args.push("--print-keymap");
        let out = recon(&home, &envs, &args);
        assert!(stdout(&out).contains("'global.help' = 'F1'"), "{args:?}");
    }
}

/// Each config file on the path applies, and the first that sets a key
/// wins it: one `[keymap]` line at a time.
#[test]
fn the_first_config_file_that_sets_a_key_wins() {
    let (home, dir) = fixture("first-wins");
    let mine = write(&dir.join("mine.toml"), "[keymap]\n'global.help' = 'F1'\n");
    let team = dir.join("team");
    write(
        &team.join("config.toml"),
        "[keymap]\n'global.help' = 'F2'\n'global.quit' = 'F3'\n",
    );
    let path = format!("{mine}:{}", team.display());
    let out = recon(&home, &[("RECON_CONFIG_PATH", &path)], &["--print-keymap"]);
    let keymap = stdout(&out);
    assert!(keymap.contains("'global.help' = 'F1'"), "{keymap}");
    assert!(keymap.contains("'global.quit' = 'F3'"), "{keymap}");
}

/// A `[keymap]` error names the file that holds the line, not the first
/// file on the path.
#[test]
fn a_keymap_error_names_the_file_that_holds_the_line() {
    let (home, dir) = fixture("keymap-error");
    let mine = write(&dir.join("mine.toml"), "[keymap]\n'global.help' = 'F1'\n");
    let team = write(&dir.join("team.toml"), "[keymap]\n'global.hepl' = 'F2'\n");
    let path = format!("{mine}:{team}");
    let out = recon(&home, &[("RECON_CONFIG_PATH", &path)], &["--print-keymap"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("team.toml"), "{stderr}");
}

/// A set file on the path is read where the path puts it, beside the set
/// files of the directories.
#[test]
fn a_set_file_on_the_path_is_read() {
    let (home, dir) = fixture("set-file");
    let small = write(&dir.join("small.toml"), "");
    let sets = write(
        &dir.join("team.filters.toml"),
        "[sets.team]\n[[sets.team.filters]]\npattern = 'x'\n",
    );
    let path = format!("{small}:{sets}");
    let out = recon(&home, &[("RECON_CONFIG_PATH", &path)], &["--print-startup"]);
    assert!(stdout(&out).contains("team.filters.toml"));
}

/// The old name still works: its directories come after the config path,
/// and each start says to use the new name.
#[test]
fn the_filter_path_appends_and_warns() {
    let (home, dir) = fixture("old-name");
    let small = write(&dir.join("small.toml"), "");
    let team = dir.join("team");
    write(
        &team.join("team.filters.toml"),
        "[sets.team]\n[[sets.team.filters]]\npattern = 'x'\n",
    );
    let out = recon(
        &home,
        &[("RECON_FILTER_PATH", team.to_str().unwrap())],
        &["--config", &small, "--print-startup"],
    );
    let report = stdout(&out);
    assert!(report.contains("team.filters.toml"), "{report}");
    assert!(report.contains("RECON_CONFIG_PATH"), "{report}");
}
