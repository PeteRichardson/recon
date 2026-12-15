//! `--version` names the active backend (#695): the model line comes from
//! the config file, so these run the binary against config homes of their
//! own, as `print_commands.rs` does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A config home under `target/`, named after the test so parallel tests
/// never share one, holding `body` as its `config.toml` (`None`: no file).
fn config_home(name: &str, body: Option<&str>) -> PathBuf {
    let home = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-fixtures-version")
        .join(name);
    fs::remove_dir_all(&home).ok();
    fs::create_dir_all(home.join("recon")).expect("create config dir");
    if let Some(body) = body {
        fs::write(home.join("recon/config.toml"), body).expect("write config.toml");
    }
    home
}

/// The binary in a clean environment, the harness `print_commands.rs` uses:
/// an exported variable of the developer's changed what these runs print.
fn recon(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon"))
        .args(args)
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

/// No `[model]` table anywhere: the line says so, and the command exits 0.
#[test]
fn version_says_which_model_it_will_ask() {
    let home = config_home("none", None);
    let out = recon(&home, &["--version"]);
    assert!(out.status.success(), "--version failed: {:?}", out.stderr);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if cfg!(feature = "llm-providers") {
        assert!(text.contains("model: none"), "{text}");
    } else {
        // A build without the provider has no model line: it has no
        // request line at all.
        assert!(!text.lines().any(|l| l.starts_with("model:")), "{text}");
    }
}

/// The table names a server: the line names the protocol, the server and
/// the model back.
#[test]
fn version_names_the_configured_server() {
    let home = config_home(
        "named",
        Some("[model]\nbase_url = \"http://localhost:8000/v1\"\nmodel = \"qwen-test\"\n"),
    );
    let out = recon(&home, &["--version"]);
    assert!(out.status.success(), "--version failed: {:?}", out.stderr);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if cfg!(feature = "llm-providers") {
        assert!(
            text.contains(
                "model: openai protocol at http://localhost:8000/v1, asking for qwen-test"
            ),
            "{text}"
        );
    } else {
        assert!(!text.lines().any(|l| l.starts_with("model:")), "{text}");
    }
}

/// A config file recon cannot parse must not stop `--version`: it is the
/// command a user reaches for when recon refuses their file (#366's shape).
#[test]
fn version_survives_a_config_file_recon_cannot_read() {
    let home = config_home("broken", Some("[keymap\n"));
    let out = recon(&home, &["--version"]);
    assert!(
        out.status.success(),
        "a broken config stopped --version: {:?}",
        out.stderr
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if cfg!(feature = "llm-providers") {
        assert!(
            text.contains("invalid config file"),
            "the line does not say why: {text}"
        );
    }
}

/// The model line comes from the config path (#730), as the running app's
/// `[model]` table does: here, from `--config-path`'s one directory, and
/// not from the broken config home.
#[test]
fn version_reads_the_config_path() {
    let home = config_home("config-path", Some("[keymap\n"));
    let team = home.join("team");
    fs::create_dir_all(&team).expect("create team dir");
    fs::write(
        team.join("config.toml"),
        "[model]\nbase_url = \"http://team:8000/v1\"\nmodel = \"team-model\"\n",
    )
    .expect("write team config");
    let out = recon(
        &home,
        &["--config-path", team.to_str().unwrap(), "--version"],
    );
    assert!(out.status.success(), "--version failed: {:?}", out.stderr);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if cfg!(feature = "llm-providers") {
        assert!(
            text.contains("model: openai protocol at http://team:8000/v1, asking for team-model"),
            "{text}"
        );
    }
}
