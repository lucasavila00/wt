use anyhow::{bail, Context, Result};
use clap::Parser;
use std::collections::BTreeMap;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use wt_control_protocol::{PaneCursor, MAX_PANE_FRAME_COLUMNS, MAX_PANE_FRAME_ROWS};
use wt_observation::{
    read_json_line, resolve_vsock_port, screen_fingerprint, valid_byobu_pane_id,
    valid_byobu_tmux_session, validate_pane_observations, write_json_line, ClientOperation,
    PaneObservation, TransportRequest, TransportResponse, VsockStream,
};

const OBSERVER_INTERVAL: Duration = Duration::from_secs(2);
const OBSERVER_INTERVAL_MIN: Duration = Duration::from_millis(1500);
const OBSERVER_INTERVAL_MAX: Duration = Duration::from_millis(2500);
const FRESHNESS_INTERVAL: Duration = Duration::from_secs(15);
const CAPTURE_PANE_OPTIONS: &[&str] = &["capture-pane", "-p", "-e"];

struct PaneTarget {
    tmux_session: String,
    pane_id: String,
    window_index: i64,
    window_name: String,
    rows: u16,
    columns: u16,
    cursor: Option<PaneCursor>,
    cwd: String,
}

#[derive(Debug, Parser)]
#[command(name = "wtg relay")]
struct Cli {
    #[arg(long)]
    gateway_unix: Option<PathBuf>,
    #[arg(long)]
    vsock_port: Option<u32>,
}

pub fn run_from(
    args: impl IntoIterator<Item = impl Into<std::ffi::OsString> + Clone>,
) -> Result<()> {
    let cli = Cli::parse_from(args);
    let vsock_port = resolve_vsock_port(cli.vsock_port)?;
    observe_panes(cli.gateway_unix, vsock_port);
    Ok(())
}

fn observe_panes(gateway_unix: Option<PathBuf>, vsock_port: u32) {
    let mut relay = Relay::default();
    let mut last_sent = Instant::now() - FRESHNESS_INTERVAL;
    loop {
        match read_panes() {
            Ok(captured) => {
                let report = relay.report(captured);
                if report.changed || last_sent.elapsed() >= FRESHNESS_INTERVAL {
                    let outcome = send_transport(
                        gateway_unix.as_ref(),
                        vsock_port,
                        ClientOperation::PaneObservations {
                            panes: report.panes,
                        },
                    );
                    match outcome {
                        Ok(response) if response.ok => {
                            relay.acknowledge(report.summary);
                            last_sent = Instant::now();
                        }
                        Ok(response) => {
                            relay.forget();
                            eprintln!(
                                "wtg relay: pane observation transport failed: {}",
                                response.error.unwrap_or_else(|| "unknown error".into())
                            );
                        }
                        Err(error) => {
                            relay.forget();
                            eprintln!("wtg relay: pane observation transport failed: {error:#}");
                        }
                    }
                }
            }
            Err(error) => eprintln!("wtg relay: read panes: {error:#}"),
        }
        std::thread::sleep(jittered_observer_interval());
    }
}

type PaneKey = (String, String);

/// What the host acknowledged for one pane: the screen it holds, and the
/// metadata that makes a report worth sending when it changes.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PaneState {
    screen_fingerprint: String,
    rows: u16,
    columns: u16,
    cursor: Option<PaneCursor>,
    window_index: i64,
    window_name: String,
    cwd: String,
}

#[derive(Default)]
struct Relay {
    acknowledged: BTreeMap<PaneKey, PaneState>,
}

struct Report {
    panes: Vec<PaneObservation>,
    summary: BTreeMap<PaneKey, PaneState>,
    changed: bool,
}

impl Relay {
    /// Lists every live pane, attaching a capture only where the host does not
    /// already hold that screen at that size.
    fn report(&self, captured: Vec<PaneObservation>) -> Report {
        let mut summary = BTreeMap::new();
        let panes = captured
            .into_iter()
            .map(|mut pane| {
                let key = (pane.tmux_session.clone(), pane.pane_id.clone());
                let state = PaneState {
                    screen_fingerprint: pane.screen_fingerprint.clone(),
                    rows: pane.rows,
                    columns: pane.columns,
                    cursor: pane.cursor,
                    window_index: pane.window_index,
                    window_name: pane.window_name.clone(),
                    cwd: pane.cwd.clone(),
                };
                let held = self.acknowledged.get(&key).is_some_and(|acknowledged| {
                    acknowledged.screen_fingerprint == state.screen_fingerprint
                        && acknowledged.rows == state.rows
                        && acknowledged.columns == state.columns
                });
                if held {
                    pane.capture = None;
                }
                summary.insert(key, state);
                pane
            })
            .collect();
        Report {
            panes,
            changed: summary != self.acknowledged,
            summary,
        }
    }

    fn acknowledge(&mut self, summary: BTreeMap<PaneKey, PaneState>) {
        self.acknowledged = summary;
    }

    /// After any failed report, assume the host holds nothing, so the next
    /// report carries every capture.
    fn forget(&mut self) {
        self.acknowledged.clear();
    }
}

fn jittered_observer_interval() -> Duration {
    let mut bytes = [0; 2];
    if getrandom::fill(&mut bytes).is_err() {
        return OBSERVER_INTERVAL;
    }
    observer_interval(u16::from_le_bytes(bytes))
}

fn observer_interval(random: u16) -> Duration {
    let range_millis = (OBSERVER_INTERVAL_MAX - OBSERVER_INTERVAL_MIN).as_millis();
    let jitter_millis = range_millis * u128::from(random) / u128::from(u16::MAX);
    OBSERVER_INTERVAL_MIN + Duration::from_millis(jitter_millis as u64)
}

fn read_panes() -> Result<Vec<PaneObservation>> {
    let output = Command::new("/usr/bin/tmux")
        .args([
            "list-panes",
            "-a",
            "-F",
            "#{session_name}\t#{pane_id}\t#{window_index}\t#{window_name}\t#{pane_current_command}\t#{pane_height}\t#{pane_width}\t#{cursor_x}\t#{cursor_y}\t#{cursor_flag}\t#{pane_current_path}",
        ])
        .output()
        .context("list Byobu panes")?;
    if !output.status.success() {
        bail!("list Byobu panes failed: {}", escaped(&output.stderr));
    }
    output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .filter_map(parse_pane_target)
        .map(capture_pane)
        .collect::<Result<Vec<_>>>()
        .and_then(|panes| {
            validate_pane_observations(&panes).map_err(anyhow::Error::msg)?;
            Ok(panes)
        })
}

fn parse_pane_target(line: &[u8]) -> Option<PaneTarget> {
    let (tmux_session, rest) = std::str::from_utf8(line).ok()?.split_once('\t')?;
    let (pane_id, rest) = rest.split_once('\t')?;
    let (window_index, rest) = rest.split_once('\t')?;
    let (window_name, command) = rest.split_once('\t')?;
    let (command, rows) = command.split_once('\t')?;
    let (rows, columns) = rows.split_once('\t')?;
    let (columns, cursor_x) = columns.split_once('\t')?;
    let (cursor_x, cursor_y) = cursor_x.split_once('\t')?;
    let (cursor_y, cursor_flag) = cursor_y.split_once('\t')?;
    let (cursor_flag, cwd) = cursor_flag.split_once('\t')?;
    let rows = rows.parse().ok()?;
    let columns = columns.parse().ok()?;
    let window_index = window_index.parse().ok()?;
    let cursor = parse_cursor(cursor_x, cursor_y, cursor_flag, rows, columns)?;
    (valid_byobu_tmux_session(tmux_session)
        && valid_byobu_pane_id(pane_id)
        && window_index >= 0
        && valid_display_text(window_name, 255)
        && valid_display_text(command, 255)
        && (1..=MAX_PANE_FRAME_ROWS).contains(&rows)
        && (1..=MAX_PANE_FRAME_COLUMNS).contains(&columns)
        && valid_display_text(cwd, 4096))
    .then(|| PaneTarget {
        tmux_session: tmux_session.to_owned(),
        pane_id: pane_id.to_owned(),
        window_index,
        window_name: window_name.to_owned(),
        rows,
        columns,
        cursor,
        cwd: cwd.to_owned(),
    })
}

/// tmux reports `cursor_flag` 1 when the pane shows its cursor and 0 when
/// it hides it; a hidden cursor has no position worth reporting.
fn parse_cursor(
    cursor_x: &str,
    cursor_y: &str,
    cursor_flag: &str,
    rows: u16,
    columns: u16,
) -> Option<Option<PaneCursor>> {
    let column = cursor_x.parse().ok()?;
    let row = cursor_y.parse().ok()?;
    match cursor_flag.parse::<u16>().ok()? {
        0 => Some(None),
        _ if row < rows && column < columns => Some(Some(PaneCursor { row, column })),
        _ => None,
    }
}

fn capture_pane(target: PaneTarget) -> Result<PaneObservation> {
    let output = Command::new("/usr/bin/tmux")
        .args(CAPTURE_PANE_OPTIONS)
        .args(["-t", &target.pane_id])
        .output()
        .with_context(|| format!("capture Byobu pane {}", target.pane_id))?;
    if !output.status.success() {
        bail!(
            "capture Byobu pane {} failed: {}",
            target.pane_id,
            escaped(&output.stderr)
        );
    }
    let capture = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(PaneObservation {
        tmux_session: target.tmux_session,
        pane_id: target.pane_id,
        window_index: target.window_index,
        window_name: target.window_name,
        screen_fingerprint: screen_fingerprint(capture.as_bytes()),
        cwd: target.cwd,
        rows: target.rows,
        columns: target.columns,
        cursor: target.cursor,
        capture: Some(capture),
    })
}

fn valid_display_text(value: &str, maximum_bytes: usize) -> bool {
    !value.is_empty() && value.len() <= maximum_bytes && !value.chars().any(char::is_control)
}

fn send_transport(
    gateway_unix: Option<&PathBuf>,
    vsock_port: u32,
    operation: ClientOperation,
) -> Result<TransportResponse> {
    let request = TransportRequest {
        protocol_version: wt_observation::PROTOCOL_VERSION,
        operation,
    };
    if let Some(path) = gateway_unix {
        let mut stream = UnixStream::connect(path)?;
        write_json_line(&mut stream, &request)?;
        return read_json_line(&mut stream).context("read pane observation response");
    }
    let mut stream = VsockStream::connect(2, vsock_port)?;
    write_json_line(&mut stream, &request)?;
    read_json_line(&mut stream).context("read pane observation response")
}

fn escaped(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .flat_map(char::escape_default)
        .take(256)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_live_panes_in_wt_byobu() {
        assert_eq!(
            parse_pane_target(b"wt-host\t%1\t0\tshell\tbash\t24\t80\t2\t1\t1\t/home/wt/wt").map(
                |target| (
                    target.tmux_session,
                    target.pane_id,
                    target.window_index,
                    target.window_name,
                    target.rows,
                    target.columns,
                    target.cursor,
                    target.cwd,
                )
            ),
            Some((
                "wt-host".into(),
                "%1".into(),
                0,
                "shell".into(),
                24,
                80,
                Some(PaneCursor { row: 1, column: 2 }),
                "/home/wt/wt".into()
            ))
        );
        // A hidden cursor reports no position, however tmux phrases it.
        assert_eq!(
            parse_pane_target(b"wt-host\t%1\t0\tshell\tbash\t24\t80\t2\t1\t0\t/home/wt/wt")
                .map(|target| target.cursor),
            Some(None)
        );
        // A visible cursor outside the pane is not a pane worth observing.
        assert!(
            parse_pane_target(b"wt-host\t%1\t0\tshell\tbash\t24\t80\t80\t1\t1\t/home/wt/wt")
                .is_none()
        );
        assert!(
            parse_pane_target(b"other\t%1\t0\tshell\tbash\t24\t80\t2\t1\t1\t/home/wt/wt").is_none()
        );
        assert!(
            parse_pane_target(b"wt-host\t%bad\t0\tshell\tbash\t24\t80\t2\t1\t1\t/home/wt/wt")
                .is_none()
        );
        assert!(
            parse_pane_target(b"wt-host\t%1\t-1\tshell\tbash\t24\t80\t2\t1\t1\t/home/wt/wt")
                .is_none()
        );
        assert!(
            parse_pane_target(b"wt-host\t%1\t0\t\tbash\t24\t80\t2\t1\t1\t/home/wt/wt").is_none()
        );
        assert!(
            parse_pane_target(b"wt-host\t%1\t0\tshell\tbash\t101\t80\t2\t1\t1\t/home/wt/wt")
                .is_none()
        );
    }

    #[test]
    fn observer_interval_has_twenty_five_percent_jitter() {
        assert_eq!(observer_interval(0), Duration::from_millis(1500));
        assert_eq!(observer_interval(u16::MAX), Duration::from_millis(2500));
    }

    fn captured(pane_id: &str, screen: &str) -> PaneObservation {
        PaneObservation {
            tmux_session: "wt-host".into(),
            pane_id: pane_id.into(),
            window_index: 0,
            window_name: "shell".into(),
            screen_fingerprint: screen_fingerprint(screen.as_bytes()),
            cwd: "/home/wt".into(),
            rows: 1,
            columns: 4,
            cursor: None,
            capture: Some(screen.into()),
        }
    }

    fn captures(report: &Report) -> Vec<Option<&str>> {
        report
            .panes
            .iter()
            .map(|pane| pane.capture.as_deref())
            .collect()
    }

    #[test]
    fn reports_send_captures_only_for_panes_the_host_does_not_hold() {
        let mut relay = Relay::default();
        let first = relay.report(vec![captured("%1", "idle"), captured("%2", "busy")]);
        assert!(first.changed);
        assert_eq!(captures(&first), [Some("idle"), Some("busy")]);
        relay.acknowledge(first.summary);

        let unchanged = relay.report(vec![captured("%1", "idle"), captured("%2", "busy")]);
        assert!(!unchanged.changed);
        assert_eq!(captures(&unchanged), [None, None]);

        let busy = relay.report(vec![captured("%1", "idle"), captured("%2", "more")]);
        assert!(busy.changed);
        assert_eq!(captures(&busy), [None, Some("more")]);
        relay.acknowledge(busy.summary);

        let mut moved = captured("%1", "idle");
        moved.cwd = "/tmp".into();
        let mut resized = captured("%2", "more");
        resized.columns = 5;
        let metadata = relay.report(vec![moved, resized]);
        assert!(metadata.changed);
        assert_eq!(captures(&metadata), [None, Some("more")]);
        relay.acknowledge(metadata.summary);

        let mut cursor_moved = captured("%1", "idle");
        cursor_moved.cwd = "/tmp".into();
        cursor_moved.cursor = Some(PaneCursor { row: 0, column: 3 });
        let mut held = captured("%2", "more");
        held.columns = 5;
        let cursor_only = relay.report(vec![cursor_moved, held]);
        assert!(cursor_only.changed);
        assert_eq!(captures(&cursor_only), [None, None]);
        assert_eq!(
            cursor_only.panes[0].cursor,
            Some(PaneCursor { row: 0, column: 3 })
        );
    }

    #[test]
    fn a_failed_report_resends_every_capture() {
        let mut relay = Relay::default();
        let first = relay.report(vec![captured("%1", "idle")]);
        relay.acknowledge(first.summary);
        relay.forget();

        let retry = relay.report(vec![captured("%1", "idle")]);
        assert!(retry.changed);
        assert_eq!(captures(&retry), [Some("idle")]);
    }

    #[test]
    fn pane_capture_contains_only_the_viewport() {
        assert_eq!(CAPTURE_PANE_OPTIONS, ["capture-pane", "-p", "-e"]);
    }
}
