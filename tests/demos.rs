//! `--demo` and `--list-demos` against the real binary (#674).
//!
//! Both are answered before recon reads a file: a tour carries its own
//! sample data and its own filters, so neither may be stopped by the
//! reader's `config.toml`. These runs pin the two things only a real
//! process can show — the exit status, and the message on stderr.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A config home whose `config.toml` is not valid TOML, under `target/`,
/// named after the test so parallel tests never share one. The same shape
/// `tests/print_commands.rs` uses (#366).
fn broken_config_home(name: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-fixtures-demos")
        .join(name);
    fs::remove_dir_all(&home).ok();
    fs::create_dir_all(home.join("recon")).expect("create config dir");
    fs::write(home.join("recon/config.toml"), "[keymap\n").expect("write config.toml");
    home
}

fn recon(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon"))
        .args(args)
        // A clean environment, not two variables removed (#367): an exported
        // `RECON_FILTER_PATH` would refuse a `--demo` run through
        // `check_demo`, which is right, but would make these runs depend on
        // the shell they were started from.
        .env_clear()
        .envs(
            ["PATH", "HOME"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .env("XDG_CONFIG_HOME", home)
        .output()
        .expect("run recon")
}

/// `--list-demos` prints the tours and exits 0. This build ships none, so
/// the line it prints says so; #675 authors the first three, and this test
/// then reads as the shape rather than the count.
#[test]
fn list_demos_names_what_the_build_ships_and_exits() {
    let home = broken_config_home("list");
    let out = recon(&home, &["--list-demos"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("no tours") || stdout.contains("recon-demo"),
        "the list says what it ships: {stdout}"
    );
}

/// A flag a tour cannot honour is refused before any file is read, with the
/// flag named, and the run exits 1 like every other refusal here (#674).
#[test]
fn a_tour_refuses_the_flags_it_cannot_honour() {
    let home = broken_config_home("conflicts");
    for (args, flag) in [
        (vec!["--set", "work"], "--set"),
        (vec!["--emit", "lines"], "--emit"),
        (vec!["--filter-path", "."], "--filter-path"),
        (vec!["--batch"], "--batch"),
        (vec!["app.log"], "PATH"),
    ] {
        let mut line = vec!["--demo", "filter-stack"];
        line.extend(args);
        let out = recon(&home, &line);
        assert_eq!(out.status.code(), Some(1), "{flag}: exits 1");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(flag), "{flag} is named: {stderr}");
        assert!(stderr.contains("--demo"), "names what asked: {stderr}");
    }
}

/// `--demo` naming no tour it ships says so, and lists what it does ship.
#[test]
fn an_unknown_tour_names_what_the_build_ships() {
    let home = broken_config_home("unknown");
    let out = recon(&home, &["--demo", "no-such-tour"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no-such-tour"), "{stderr}");
    assert!(stderr.contains("no tours"), "says what it ships: {stderr}");
}

/// The two are one question — what tours are there, and run one — so they
/// refuse each other rather than one winning in silence.
#[test]
fn the_two_tour_flags_refuse_each_other() {
    let home = broken_config_home("both");
    let out = recon(&home, &["--demo", "filter-stack", "--list-demos"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--list-demos"), "{stderr}");
}

/// The property both flags exist for: a config file recon cannot read does
/// not stop them, because neither reads it.
#[test]
fn a_broken_config_file_does_not_stop_a_tour_start() {
    let home = broken_config_home("broken");

    let listed = recon(&home, &["--list-demos"]);
    assert!(
        listed.status.success(),
        "--list-demos reads no config: {}",
        String::from_utf8_lossy(&listed.stderr)
    );

    let refused = recon(&home, &["--demo", "filter-stack", "--set", "work"]);
    assert_eq!(refused.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("--set"),
        "the conflict is refused, not the config file: {stderr}"
    );
}
