//! The owner gate from the outside: with no account that owns Minecraft: Java Edition in the
//! launcher, neither `horizon-launcher play` nor the MCP server's play starts the game.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const REFUSED: &str = "Sign in with a Microsoft account that owns Minecraft: Java Edition to play.";

/// Fresh homes with one installed (not prepared) version and an offline name from an older
/// launcher, as a player who played offline before the gate has.
fn home(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("horizon-owner-gate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let version = root.join("launcher/versions/v2026.10.27.01");
    std::fs::create_dir_all(&version).unwrap();
    std::fs::write(version.join(".installed"), "").unwrap();
    std::fs::write(
        root.join("launcher/accounts.json"),
        r#"{"accounts":[],"selected":null,"offline":["Builder_1"],"offline_selected":"Builder_1"}"#,
    )
    .unwrap();
    root
}

fn launcher(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_horizon-launcher"));
    cmd.args(args)
        .env("HORIZON_HOME", root.join("game"))
        .env("HORIZON_LAUNCHER_HOME", root.join("launcher"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("HORIZON_LAUNCHER_NO_SELF_UPDATE", "1")
        .env("HORIZON_NO_AUDIO", "1")
        .env("HORIZON_TELEMETRY_URL", "off")
        // Memory only: the test never reads the player's keychain.
        .env("HORIZON_NO_KEYCHAIN", "1")
        .env("HORIZON_MSA_CLIENT_ID", "test-client");
    cmd
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

#[test]
fn the_cli_refuses_to_play_without_an_owner() {
    let root = home("cli");
    let out = launcher(&root, &["play"]).output().unwrap();
    let said = text(&out);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains(REFUSED), "{said}");
    assert!(said.contains("horizon-launcher account sign-in"), "{said}");
    // Nothing of the game ran, and a refusal doesn't rewrite the accounts.
    assert!(!root.join("game/sessions").exists());
    let accounts = std::fs::read_to_string(root.join("launcher/accounts.json")).unwrap();
    assert!(accounts.contains("Builder_1"), "{accounts}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_offline_account_added_by_cli_is_listed_and_cannot_refresh() {
    let root = home("offline-added");
    let added = launcher(&root, &["account", "add-offline", "Steve"])
        .output()
        .unwrap();
    assert!(added.status.success(), "{}", text(&added));

    let listed = launcher(&root, &["account", "list", "--json"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "{}", text(&listed));
    let value: serde_json::Value =
        serde_json::from_slice(&listed.stdout).expect("account list --json prints JSON");
    let steve = value["accounts"]
        .as_array()
        .expect("accounts is an array")
        .iter()
        .find(|a| a["name"] == "Steve")
        .expect("Steve is listed");
    assert_eq!(steve["offline"], true, "{value}");
    assert_eq!(value["can_play"], true, "{value}");

    let refreshed = launcher(&root, &["account", "refresh", "Steve"])
        .output()
        .unwrap();
    assert!(!refreshed.status.success(), "{}", text(&refreshed));
    assert!(
        text(&refreshed).contains("Offline accounts don't have a Microsoft session."),
        "{}",
        text(&refreshed)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn prepare_download_tries_mojang_without_signing_in() {
    let root = home("prepare-download");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../research-lock.json"),
        root.join("launcher/versions/v2026.10.27.01/research-lock.json"),
    )
    .unwrap();
    // A dead proxy makes Mojang's version file fail fast, whatever the network here allows: the
    // point is that the download is tried at all, with nobody signed in.
    let out = launcher(
        &root,
        &["prepare", "--download", "--version", "v2026.10.27.01"],
    )
    .current_dir(&root)
    .env("HOME", &root)
    .env("HORIZON_LAUNCHER_TRASH", root.join("trash"))
    .env("HORIZON_LAUNCHER_CLIPBOARD", root.join("clipboard"))
    .env("HORIZON_LAUNCHER_DESKTOP", root.join("desktop"))
    .env("HTTPS_PROXY", "http://127.0.0.1:9")
    .env("https_proxy", "http://127.0.0.1:9")
    .env("ALL_PROXY", "http://127.0.0.1:9")
    .env("all_proxy", "http://127.0.0.1:9")
    .env("NO_PROXY", "")
    .env("no_proxy", "")
    .output()
    .unwrap();
    let said = text(&out);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("Downloading 26.3 from Mojang"), "{said}");
    assert!(
        said.contains("Horizon tried to download 26.3 from Mojang, but:"),
        "{said}"
    );
    assert!(
        !said.contains(
            "Sign in with a Microsoft account that owns Minecraft: Java Edition to download"
        ),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_mcp_server_refuses_to_play_without_an_owner() {
    let root = home("mcp");
    let mut child = launcher(&root, &["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"play","arguments":{}}}"#,
    ];
    let mut stdin = child.stdin.take().unwrap();
    for r in requests {
        writeln!(stdin, "{r}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let reply = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|v| v["id"] == 2)
        .expect("a reply to play");
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    let said = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert!(said.contains(REFUSED), "{said}");
    let _ = std::fs::remove_dir_all(&root);
}
