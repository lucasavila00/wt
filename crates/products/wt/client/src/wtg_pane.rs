//! `wtg pane send|new|kill`: the guest side of `wt pane`. Each acts only on
//! panes of a validated Byobu session, through the guest's own tmux.

use super::{escaped, os_str, require_pane};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::io::Read;
use std::process::Command;

const TMUX: &str = "/usr/bin/tmux";
const BYOBU: &str = "/usr/bin/byobu-tmux";

/// `wtg pane send SESSION PANE_ID [KEY...]`: types stdin literally, then the
/// named keys in order.
pub(super) fn send(args: &[OsString]) -> Result<()> {
    let [tmux_session, pane_id, keys @ ..] = args else {
        bail!("usage: wtg pane send <TMUX_SESSION> <PANE_ID> [KEY...] < TEXT");
    };
    let (tmux_session, pane_id) = (os_str(tmux_session)?, os_str(pane_id)?);
    let keys = keys.iter().map(os_str).collect::<Result<Vec<_>>>()?;
    for key in &keys {
        validate_key(key)?;
    }
    require_pane(tmux_session, pane_id, true)?;
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .context("read text to send")?;
    if !text.is_empty() {
        tmux(
            &["send-keys", "-t", pane_id, "-l", "--", &text],
            "type text",
        )?;
    }
    for key in keys {
        tmux(&["send-keys", "-t", pane_id, key], "send key")?;
    }
    Ok(())
}

/// `wtg pane new SESSION [--name NAME] [--cwd DIR]`: opens a window running
/// the user's shell, types the command line read from stdin, and prints the
/// new pane ID. Typing it into an interactive shell gives the command the
/// same environment as a pane the user opened, and leaves a shell behind when
/// it exits.
pub(super) fn new(args: &[OsString]) -> Result<()> {
    let [tmux_session, options @ ..] = args else {
        bail!("usage: wtg pane new <TMUX_SESSION> [--name NAME] [--cwd DIR] < COMMAND_LINE");
    };
    let tmux_session = os_str(tmux_session)?;
    if !wt_observation::valid_byobu_tmux_session(tmux_session) {
        bail!("invalid Byobu tmux session: {tmux_session}");
    }
    let mut name = None;
    let mut cwd = None;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let value = options
            .next()
            .with_context(|| format!("missing value for {option:?}"))?;
        match os_str(option)? {
            "--name" => name = Some(os_str(value)?),
            "--cwd" => cwd = Some(guest_dir(os_str(value)?)?),
            other => bail!("unknown pane new option {other:?}"),
        }
    }
    let mut command_line = String::new();
    std::io::stdin()
        .read_to_string(&mut command_line)
        .context("read command line")?;
    if command_line.trim().is_empty() || command_line.contains('\n') {
        bail!("command line must be one non-empty line");
    }

    ensure_session(tmux_session)?;
    let target = format!("{tmux_session}:");
    let mut window = vec!["new-window", "-d", "-P", "-F", "#{pane_id}", "-t", &target];
    if let Some(name) = name {
        window.extend(["-n", name]);
    }
    if let Some(cwd) = &cwd {
        window.extend(["-c", cwd]);
    }
    let pane_id = tmux(&window, "open window")?;
    let pane_id = pane_id.trim();
    if !wt_observation::valid_byobu_pane_id(pane_id) {
        bail!(
            "tmux returned an invalid pane ID: {}",
            pane_id.escape_default()
        );
    }
    tmux(
        &["send-keys", "-t", pane_id, "-l", "--", &command_line],
        "type command",
    )?;
    tmux(&["send-keys", "-t", pane_id, "Enter"], "start command")?;
    println!("{pane_id}");
    Ok(())
}

/// `wtg pane kill SESSION PANE_ID`: closes the pane, running or not.
pub(super) fn kill(args: &[OsString]) -> Result<()> {
    let [tmux_session, pane_id] = args else {
        bail!("usage: wtg pane kill <TMUX_SESSION> <PANE_ID>");
    };
    let (tmux_session, pane_id) = (os_str(tmux_session)?, os_str(pane_id)?);
    require_pane(tmux_session, pane_id, false)?;
    tmux(&["kill-pane", "-t", pane_id], "close pane")?;
    Ok(())
}

/// Accepts tmux key names an agent needs to steer a terminal program.
fn validate_key(key: &str) -> Result<()> {
    const NAMED: &[&str] = &[
        "Enter", "Escape", "Tab", "BTab", "BSpace", "Space", "Up", "Down", "Left", "Right", "Home",
        "End", "PPage", "NPage", "DC", "IC",
    ];
    let control = key
        .strip_prefix("C-")
        .is_some_and(|letter| letter.len() == 1 && letter.as_bytes()[0].is_ascii_lowercase());
    let function = key
        .strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=12).contains(&number));
    if NAMED.contains(&key) || control || function {
        return Ok(());
    }
    bail!(
        "unsupported key {key:?}; use one of {}, C-a..C-z or F1..F12",
        NAMED.join(", ")
    )
}

/// Resolves `~`, `~/...` and relative paths against the guest home and
/// requires a directory.
fn guest_dir(value: &str) -> Result<String> {
    let home = std::env::var("HOME").context("HOME is not set")?;
    let path = match value.strip_prefix('~') {
        Some("") => home,
        Some(rest) if rest.starts_with('/') => format!("{home}{rest}"),
        _ if value.starts_with('/') => value.to_owned(),
        _ => format!("{home}/{value}"),
    };
    if !std::path::Path::new(&path).is_dir() {
        bail!("no such directory in the world: {path}");
    }
    Ok(path)
}

/// Creates the Byobu session the way `wt-guest-shell` does when nobody has
/// attached yet, under the same lock.
fn ensure_session(tmux_session: &str) -> Result<()> {
    let state = std::env::var("XDG_STATE_HOME")
        .or_else(|_| std::env::var("HOME").map(|home| format!("{home}/.local/state")))
        .context("HOME is not set")?;
    let lock = format!("{state}/wt/host-shell.lock");
    std::fs::create_dir_all(format!("{state}/wt")).context("create WT state directory")?;
    let script = format!(
        "{BYOBU} has-session -t {tmux_session} 2>/dev/null || \
         {BYOBU} -f /usr/local/share/wt-tmux.conf new-session -d -s {tmux_session} /bin/bash"
    );
    let output = Command::new("/usr/bin/flock")
        .args([&lock, "/bin/sh", "-c", &script])
        .output()
        .context("start the Byobu session")?;
    if !output.status.success() {
        bail!(
            "could not start the Byobu session: status {}; stderr {}",
            output.status,
            escaped(&output.stderr)
        );
    }
    Ok(())
}

fn tmux(args: &[&str], action: &str) -> Result<String> {
    let output = Command::new(TMUX)
        .args(args)
        .output()
        .with_context(|| format!("{action} with tmux"))?;
    if !output.status.success() {
        bail!(
            "could not {action}: status {}; stderr {}",
            output.status,
            escaped(&output.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_allow_listed_keys() {
        for key in ["Enter", "Escape", "C-c", "F12", "PPage"] {
            validate_key(key).unwrap();
        }
        for key in ["C-C", "C-cc", "F13", "M-x", "Enter;kill-server", ""] {
            validate_key(key).unwrap_err();
        }
        insta::assert_snapshot!(validate_key("M-x").unwrap_err(), @r#"unsupported key "M-x"; use one of Enter, Escape, Tab, BTab, BSpace, Space, Up, Down, Left, Right, Home, End, PPage, NPage, DC, IC, C-a..C-z or F1..F12"#);
    }

    #[test]
    fn resolves_guest_home_directories() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(guest_dir("~").unwrap(), home);
        assert_eq!(guest_dir("~/").unwrap(), format!("{home}/"));
        assert_eq!(guest_dir("/").unwrap(), "/");
        assert_eq!(guest_dir(".").unwrap(), format!("{home}/."));
        guest_dir("/definitely/not/a/dir").unwrap_err();
    }

    #[test]
    fn rejects_unknown_new_options_before_touching_tmux() {
        let error = new(&["wt-host".into(), "--nope".into(), "x".into()]).unwrap_err();
        insta::assert_snapshot!(error, @r#"unknown pane new option "--nope""#);
    }
}
