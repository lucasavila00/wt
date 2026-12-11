use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::process::Command;

const HELP: &str = r"WT guest runtime

USAGE:
    wtg <COMMAND>

COMMANDS:
    help     Print this help message
    relay    Run the guest pane-observation relay
    pane     Guest Byobu pane helpers
    control  Relay one control request on stdin to the host server (used by `wt`)
";

fn main() {
    let args = std::env::args_os().collect::<Vec<_>>();
    if let Err(error) = run(args) {
        eprintln!("wtg: {error:#}");
        std::process::exit(1);
    }
}

fn run(mut args: Vec<OsString>) -> Result<()> {
    let command = args.get(1).and_then(|arg| arg.to_str());
    match command {
        Some("help" | "--help" | "-h") => {
            if args.len() != 2 {
                bail!("usage: wtg help");
            }
            print!("{HELP}");
            Ok(())
        }
        Some("relay") => {
            args.remove(1);
            args[0] = "wtg relay".into();
            wt_observation::relay_command::run_from(args)
        }
        Some("pane") => run_pane(&args[2..]),
        Some("control") => {
            if args.len() != 2 {
                bail!("usage: wtg control");
            }
            relay_control(std::io::stdin().lock(), std::io::stdout().lock())
        }
        Some(other) => bail!("unknown guest command {other:?}; run `wtg help` for usage"),
        None => bail!("missing guest command; run `wtg help` for usage"),
    }
}

/// Forwards one control request to the host's `wts` over vsock. The host
/// knows which world is calling from the connection itself.
fn relay_control(mut input: impl std::io::Read, mut output: impl std::io::Write) -> Result<()> {
    use wt_observation::DuplexStream as _;
    let mut request = Vec::new();
    input
        .read_to_end(&mut request)
        .context("read control request")?;
    let mut stream = wt_observation::VsockStream::connect(
        HOST_VSOCK_CID,
        wt_control_protocol::CONTROL_VSOCK_PORT,
    )
    .context("connect to the host WT server over vsock")?;
    std::io::Write::write_all(&mut stream, &request).context("send control request")?;
    stream
        .shutdown_stream(std::net::Shutdown::Write)
        .context("finish control request")?;
    std::io::copy(&mut stream, &mut output).context("receive control response")?;
    Ok(())
}

/// vsock CID of the host, from a guest's point of view.
const HOST_VSOCK_CID: u32 = 2;

fn run_pane(args: &[OsString]) -> Result<()> {
    match args {
        [command, tmux_session, pane_id] if command == "focus" => {
            println!("{}", focus_pane(os_str(tmux_session)?, os_str(pane_id)?)?);
            Ok(())
        }
        [command, ..] if command == "focus" => {
            bail!("usage: wtg pane focus <TMUX_SESSION> <PANE_ID>")
        }
        [command, rest @ ..] if command == "send" => pane::send(rest),
        [command, rest @ ..] if command == "new" => pane::new(rest),
        [command, rest @ ..] if command == "kill" => pane::kill(rest),
        [command, ..] => bail!("unknown pane command {command:?}"),
        [] => bail!("missing pane command; expected focus, send, new or kill"),
    }
}

fn focus_pane(tmux_session: &str, pane_id: &str) -> Result<String> {
    require_pane(tmux_session, pane_id, true)?;

    let output = Command::new("/usr/bin/tmux")
        .args([
            "select-window",
            "-t",
            pane_id,
            ";",
            "select-pane",
            "-t",
            pane_id,
        ])
        .output()
        .context("focus Byobu pane")?;
    if !output.status.success() || !output.stdout.is_empty() {
        bail!(
            "could not focus Byobu pane: status {}; stdout {}; stderr {}",
            output.status,
            escaped(&output.stdout),
            escaped(&output.stderr)
        );
    }

    Ok(format!("{tmux_session}:{pane_id}"))
}

/// Checks that `pane_id` is a pane of the Byobu session `tmux_session`, and
/// that its program is still running when `live` is set.
fn require_pane(tmux_session: &str, pane_id: &str, live: bool) -> Result<()> {
    if !wt_observation::valid_byobu_tmux_session(tmux_session) {
        bail!("invalid Byobu tmux session: {tmux_session}");
    }
    if !wt_observation::valid_byobu_pane_id(pane_id) {
        bail!("invalid Byobu pane ID: {pane_id}");
    }

    let expected_prefix = format!("{tmux_session}:{pane_id}:");
    let output = Command::new("/usr/bin/tmux")
        .args([
            "display-message",
            "-p",
            "-t",
            pane_id,
            "#{session_name}:#{pane_id}:#{pane_current_command}:#{pane_dead}",
        ])
        .output()
        .context("inspect Byobu pane")?;
    let actual = String::from_utf8_lossy(&output.stdout);
    let actual = actual.strip_suffix('\n').unwrap_or(&actual);
    let parts = actual.splitn(4, ':').collect::<Vec<_>>();
    if !output.status.success()
        || parts.len() != 4
        || format!("{}:{}:", parts[0], parts[1]) != expected_prefix
        || (live && parts[3] != "0")
    {
        bail!(
            "Byobu pane mismatch: status {}; expected live pane {expected_prefix}*; actual stdout {}; stderr {}",
            output.status,
            escaped(&output.stdout),
            escaped(&output.stderr)
        );
    }
    Ok(())
}

fn os_str(value: &OsString) -> Result<&str> {
    value.to_str().context("pane arguments must be UTF-8")
}

#[path = "wtg_pane.rs"]
mod pane;

fn escaped(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).escape_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_help_lists_public_guest_commands() {
        insta::assert_snapshot!(HELP, @"
        WT guest runtime

        USAGE:
            wtg <COMMAND>

        COMMANDS:
            help     Print this help message
            relay    Run the guest pane-observation relay
            pane     Guest Byobu pane helpers
            control  Relay one control request on stdin to the host server (used by `wt`)
        ");
    }

    #[test]
    fn missing_command_points_to_help() {
        let error = run(vec!["wtg".into()]).unwrap_err();

        assert_eq!(
            error.to_string(),
            "missing guest command; run `wtg help` for usage"
        );
    }

    #[test]
    fn pane_focus_reaches_the_guest_focus_command() {
        let error = run(vec![
            "wtg".into(),
            "pane".into(),
            "focus".into(),
            "other".into(),
            "%1".into(),
        ])
        .unwrap_err();

        insta::assert_snapshot!(error, @"invalid Byobu tmux session: other");
    }
}
