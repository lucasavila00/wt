//! `wt pane`: start, watch, steer, wait for and stop programs in world
//! terminal panes. Reading uses the server's pane observations; acting goes
//! through the world's SSH to the guest `wtg pane` helpers.

use anyhow::{bail, Context as _, Result};
use clap::Subcommand;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read as _;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;
use wt_client::config::{ClientConfig, Context};
use wt_client::remote::{self, Access};
use wt_control_protocol::{
    ApiRequest, Operation, PaneFrame, PaneObservation, PaneRender, Response, WorldName,
};

/// The Byobu session WT observes and opens panes in.
const SESSION: &str = "wt-host";
const WTG: &str = "/usr/local/bin/wtg";
const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// How long `pane send --show` waits for the relay to report the send's effect:
/// one relay poll (up to 2.5s of jitter) plus time for the program to react.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(5);
/// Exit status of `wt pane wait` when the timeout passes, like `timeout(1)`.
const WAIT_TIMEOUT: i32 = 124;

#[derive(Debug, Subcommand)]
pub(crate) enum PaneCommand {
    /// List the panes WT observes, as `CONTEXT.WORLD:%ID` targets.
    Ls {
        /// Print panes as a JSON array.
        #[arg(long)]
        json: bool,
    },
    /// Print a pane's current screen.
    Show {
        /// Pane as `[CONTEXT.]WORLD:WINDOW`; WINDOW is a Byobu window index or
        /// name, or a pane ID such as `%3`.
        target: String,
        /// Print the screen as JSON with a change fingerprint.
        #[arg(long)]
        json: bool,
    },
    /// Open a Byobu window in a world and run a command there; prints its target.
    New {
        /// World as `WORLD` or `CONTEXT.WORLD`.
        world: String,
        /// Window name.
        #[arg(long)]
        name: Option<String>,
        /// Guest directory to start in; relative paths start at the guest home.
        #[arg(long, value_name = "DIR")]
        cwd: Option<String>,
        /// Print the new pane as JSON.
        #[arg(long)]
        json: bool,
        /// Command and arguments, after `--`.
        #[arg(last = true, required = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Type text into a pane, then press keys.
    Send {
        /// Pane as `[CONTEXT.]WORLD:WINDOW`.
        target: String,
        /// Press Enter after the text and keys.
        #[arg(long)]
        enter: bool,
        /// Wait until the observed screen changes, then print it like `show`.
        #[arg(long)]
        show: bool,
        /// Press a key after the text: Enter, Escape, Tab, Up, C-c, F1, ...
        #[arg(long = "key", value_name = "KEY")]
        keys: Vec<String>,
        /// Text typed literally; `-` reads it from standard input.
        text: Option<String>,
    },
    /// Wait until a pane's screen is quiet or matches a pattern, then print it.
    Wait {
        /// Pane as `[CONTEXT.]WORLD:WINDOW`.
        target: String,
        /// Return once the screen has not changed for this many seconds.
        #[arg(long, value_name = "SECONDS")]
        quiet: Option<u64>,
        /// Return once a screen line matches this regular expression.
        #[arg(long, value_name = "REGEX")]
        until: Option<String>,
        /// Give up after this many seconds and exit 124.
        #[arg(long, value_name = "SECONDS", default_value_t = 600)]
        timeout: u64,
        /// Print the final screen as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Close a pane and stop its program.
    Kill {
        /// Pane as `[CONTEXT.]WORLD:WINDOW`.
        target: String,
    },
}

#[derive(Debug, Serialize)]
struct PaneJson<'a> {
    target: String,
    context: &'a str,
    world: &'a str,
    pane_id: &'a str,
    window_index: i64,
    window_name: &'a str,
    cwd: &'a str,
    rows: u16,
    columns: u16,
}

#[derive(Debug, Serialize)]
struct ScreenJson<'a> {
    target: String,
    pane_id: &'a str,
    cwd: &'a str,
    rows: u16,
    columns: u16,
    fingerprint: String,
    lines: Vec<String>,
}

pub(crate) fn run(config: &ClientConfig, command: PaneCommand) -> Result<i32> {
    match command {
        PaneCommand::Ls { json } => list(config, json)?,
        PaneCommand::Show { target, json } => {
            let pane = Pane::resolve(config, &target)?;
            print_screen(&pane, json)?;
        }
        PaneCommand::New {
            world,
            name,
            cwd,
            json,
            command,
        } => open(config, &world, name, cwd, json, &command)?,
        PaneCommand::Send {
            target,
            enter,
            show,
            mut keys,
            text,
        } => {
            if enter {
                keys.push("Enter".to_owned());
            }
            let text = match text.as_deref() {
                Some("-") => {
                    let mut text = String::new();
                    std::io::stdin()
                        .read_to_string(&mut text)
                        .context("read text from standard input")?;
                    text
                }
                Some(text) => text.to_owned(),
                None => String::new(),
            };
            if text.is_empty() && keys.is_empty() {
                bail!("nothing to send; give TEXT, --key or --enter");
            }
            let pane = Pane::resolve(config, &target)?;
            let before = pane.observation.render.clone();
            let mut command = helper(&["send", SESSION, &pane.observation.pane_id]);
            command.extend(keys);
            pane.guest(config, command, text.as_bytes())?;
            if show {
                let pane = wait_for_change(&pane, &before)?;
                print_screen(&pane, false)?;
            }
        }
        PaneCommand::Wait {
            target,
            quiet,
            until,
            timeout,
            json,
        } => return wait(config, &target, quiet, until.as_deref(), timeout, json),
        PaneCommand::Kill { target } => {
            let pane = Pane::resolve(config, &target)?;
            pane.guest(
                config,
                helper(&["kill", SESSION, &pane.observation.pane_id]),
                b"",
            )?;
        }
    }
    Ok(0)
}

/// One observed pane and the context that reported it.
struct Pane<'a> {
    context: &'a Context,
    observation: PaneObservation,
}

impl<'a> Pane<'a> {
    fn resolve(config: &'a ClientConfig, target: &str) -> Result<Self> {
        let (world, window) = split_target(target)?;
        let (context, name) = crate::resolve_operation_target(config, world)?;
        let panes = world_panes(context, &name)?;
        let observation = select(&panes, window, &format!("{}.{name}", context.name))?.clone();
        Ok(Self {
            context,
            observation,
        })
    }

    fn target(&self) -> String {
        pane_target(&self.context.name, &self.observation)
    }

    /// Runs a guest helper over the world's SSH.
    fn guest(&self, config: &ClientConfig, command: Vec<String>, input: &[u8]) -> Result<String> {
        let world = format!("{}.{}", self.context.name, self.observation.world_name);
        let (context, world) = crate::resolve_world(config, &world)?;
        remote::output(&Access::new(context, &world)?, command, input)
    }
}

fn helper(args: &[&str]) -> Vec<String> {
    [WTG, "pane"]
        .iter()
        .chain(args)
        .map(|arg| (*arg).to_owned())
        .collect()
}

fn pane_target(context: &str, pane: &PaneObservation) -> String {
    format!("{context}.{}:{}", pane.world_name, pane.pane_id)
}

/// Splits `[CONTEXT.]WORLD:WINDOW`; world and context names cannot contain `:`.
fn split_target(target: &str) -> Result<(&str, &str)> {
    match target.split_once(':') {
        Some((world, window)) if !world.is_empty() && !window.is_empty() => Ok((world, window)),
        _ => bail!("pane target must be [CONTEXT.]WORLD:WINDOW, got {target:?}"),
    }
}

fn list_panes(context: &Context) -> Result<Vec<PaneObservation>> {
    let response =
        wt_client::transport::call(context, &ApiRequest::new(Operation::ListPaneObservations))?;
    let Response::PaneObservations { panes } = response else {
        bail!(
            "context {} returned the wrong response for panes",
            context.name
        );
    };
    Ok(panes)
}

fn world_panes(context: &Context, world: &WorldName) -> Result<Vec<PaneObservation>> {
    Ok(list_panes(context)?
        .into_iter()
        .filter(|pane| &pane.world_name == world && pane.tmux_session == SESSION)
        .collect())
}

/// Picks the pane `window` names: a pane ID, a window index or a window name.
fn select<'p>(
    panes: &'p [PaneObservation],
    window: &str,
    world: &str,
) -> Result<&'p PaneObservation> {
    let matches = panes
        .iter()
        .filter(|pane| {
            if window.starts_with('%') {
                pane.pane_id == window
            } else if let Ok(index) = window.parse::<i64>() {
                pane.render.window_index == index
            } else {
                pane.render.window_name == window
            }
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [pane] => Ok(pane),
        [] => bail!("no pane {world}:{window}; run `wt pane ls` to see the panes WT observes"),
        many => bail!(
            "pane {world}:{window} is ambiguous; use one of {}",
            many.iter()
                .map(|pane| format!("{world}:{}", pane.pane_id))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The screen as text, one line per row, wide characters once and trailing
/// spaces trimmed.
fn screen_lines(frame: &PaneFrame) -> Vec<String> {
    (0..frame.rows)
        .map(|row| {
            let mut line = String::new();
            let mut column = 0;
            while let Some(cell) = frame.cell(row, column) {
                line.push_str(&cell.text);
                column += u16::try_from(cell.text.width().max(1)).unwrap_or(1);
            }
            line.truncate(line.trim_end().len());
            line
        })
        .collect()
}

fn fingerprint(lines: &[String]) -> String {
    format!("{:x}", Sha256::digest(lines.join("\n").as_bytes()))
}

fn list(config: &ClientConfig, json: bool) -> Result<()> {
    let mut panes = Vec::new();
    for context in &config.contexts {
        for pane in list_panes(context)? {
            panes.push((context.name.as_str(), pane));
        }
    }
    if json {
        let records = panes
            .iter()
            .map(|(context, pane)| PaneJson {
                target: pane_target(context, pane),
                context,
                world: pane.world_name.as_str(),
                pane_id: &pane.pane_id,
                window_index: pane.render.window_index,
                window_name: &pane.render.window_name,
                cwd: &pane.cwd,
                rows: pane.render.frame.rows,
                columns: pane.render.frame.columns,
            })
            .collect::<Vec<_>>();
        return crate::print_json(&records);
    }
    print!("{}", format_list(&panes));
    Ok(())
}

fn format_list(panes: &[(&str, PaneObservation)]) -> String {
    let rows = std::iter::once([
        "TARGET".to_owned(),
        "WINDOW".to_owned(),
        "SIZE".to_owned(),
        "CWD".to_owned(),
    ])
    .chain(panes.iter().map(|(context, pane)| {
        [
            pane_target(context, pane),
            format!("{}:{}", pane.render.window_index, pane.render.window_name),
            format!("{}x{}", pane.render.frame.columns, pane.render.frame.rows),
            pane.cwd.clone(),
        ]
    }))
    .collect::<Vec<_>>();
    let mut widths = [0; 3];
    for row in &rows {
        for (width, value) in widths.iter_mut().zip(row) {
            *width = (*width).max(value.chars().count());
        }
    }
    rows.iter()
        .map(|row| {
            format!(
                "{:<a$}  {:<b$}  {:<c$}  {}\n",
                row[0],
                row[1],
                row[2],
                row[3],
                a = widths[0],
                b = widths[1],
                c = widths[2]
            )
        })
        .collect()
}

fn print_screen(pane: &Pane<'_>, json: bool) -> Result<()> {
    let lines = screen_lines(&pane.observation.render.frame);
    if json {
        return crate::print_json(&ScreenJson {
            target: pane.target(),
            pane_id: &pane.observation.pane_id,
            cwd: &pane.observation.cwd,
            rows: pane.observation.render.frame.rows,
            columns: pane.observation.render.frame.columns,
            fingerprint: fingerprint(&lines),
            lines,
        });
    }
    let end = lines
        .iter()
        .rposition(|line| !line.is_empty())
        .map_or(0, |last| last + 1);
    for line in &lines[..end] {
        println!("{line}");
    }
    Ok(())
}

fn open(
    config: &ClientConfig,
    world: &str,
    name: Option<String>,
    cwd: Option<String>,
    json: bool,
    command: &[String],
) -> Result<()> {
    let (context, world) = crate::resolve_world(config, world)?;
    let mut helper = helper(&["new", SESSION]);
    if let Some(name) = name {
        helper.extend(["--name".to_owned(), name]);
    }
    if let Some(cwd) = cwd {
        helper.extend(["--cwd".to_owned(), cwd]);
    }
    let command_line = command
        .iter()
        .map(|argument| remote::shell_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    let pane_id = remote::output(
        &Access::new(context, &world)?,
        helper,
        command_line.as_bytes(),
    )?;
    let pane_id = pane_id.trim();
    let target = format!("{}.{}:{pane_id}", context.name, world.name);
    if json {
        #[derive(Serialize)]
        struct NewJson<'a> {
            target: &'a str,
            pane_id: &'a str,
        }
        return crate::print_json(&NewJson {
            target: &target,
            pane_id,
        });
    }
    println!("{target}");
    Ok(())
}

/// Polls the server's observations until the pane's render differs from
/// `before`, so a screen printed after `pane send` is never the pre-send one.
/// On timeout the latest observation is returned as-is; the send already
/// landed in the guest, so this must not fail or invite a retry.
fn wait_for_change<'a>(pane: &Pane<'a>, before: &PaneRender) -> Result<Pane<'a>> {
    let deadline = Instant::now() + CHANGE_TIMEOUT;
    let mut latest = Pane {
        context: pane.context,
        observation: pane.observation.clone(),
    };
    loop {
        let panes = world_panes(pane.context, &pane.observation.world_name)?;
        let Some(next) = panes
            .into_iter()
            .find(|candidate| candidate.pane_id == pane.observation.pane_id)
        else {
            bail!("pane {} is gone", pane.target());
        };
        latest.observation = next;
        if screen_changed(before, &latest.observation.render) {
            return Ok(latest);
        }
        if Instant::now() >= deadline {
            eprintln!(
                "wt: screen of {} did not change within {}s",
                pane.target(),
                CHANGE_TIMEOUT.as_secs()
            );
            return Ok(latest);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// A changed frame, color-only changes included: the render carries the cells'
/// colors and styles, unlike the text fingerprint printed by `show --json`.
fn screen_changed(before: &PaneRender, after: &PaneRender) -> bool {
    before != after
}

fn wait(
    config: &ClientConfig,
    target: &str,
    quiet: Option<u64>,
    until: Option<&str>,
    timeout: u64,
    json: bool,
) -> Result<i32> {
    if quiet.is_none() && until.is_none() {
        bail!("give --quiet SECONDS, --until REGEX or both");
    }
    let until = until
        .map(regex::Regex::new)
        .transpose()
        .context("invalid --until pattern")?;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout);
    // A pane `wt pane new` just opened appears once the relay reports it.
    let mut pane = loop {
        match Pane::resolve(config, target) {
            Ok(pane) => break pane,
            Err(_) if Instant::now() < deadline => std::thread::sleep(POLL_INTERVAL),
            Err(error) => return Err(error),
        }
    };
    let mut condition = Condition::new(quiet.map(Duration::from_secs), until, started);
    loop {
        let lines = screen_lines(&pane.observation.render.frame);
        let now = Instant::now();
        if condition.met(&lines, now) {
            print_screen(&pane, json)?;
            return Ok(0);
        }
        if now >= deadline {
            print_screen(&pane, json)?;
            eprintln!(
                "wt: timed out after {timeout}s waiting for {}",
                pane.target()
            );
            return Ok(WAIT_TIMEOUT);
        }
        std::thread::sleep(POLL_INTERVAL);
        let panes = world_panes(pane.context, &pane.observation.world_name)?;
        let Some(next) = panes
            .into_iter()
            .find(|candidate| candidate.pane_id == pane.observation.pane_id)
        else {
            bail!("pane {} is gone", pane.target());
        };
        pane.observation = next;
    }
}

/// When `wt pane wait` returns: a quiet screen, a matching line, or either.
struct Condition {
    quiet: Option<Duration>,
    until: Option<regex::Regex>,
    fingerprint: Option<String>,
    changed_at: Instant,
}

impl Condition {
    fn new(quiet: Option<Duration>, until: Option<regex::Regex>, now: Instant) -> Self {
        Self {
            quiet,
            until,
            fingerprint: None,
            changed_at: now,
        }
    }

    fn met(&mut self, lines: &[String], now: Instant) -> bool {
        if let Some(until) = &self.until {
            if lines.iter().any(|line| until.is_match(line)) {
                return true;
            }
        }
        let current = fingerprint(lines);
        if self.fingerprint.as_ref() != Some(&current) {
            self.fingerprint = Some(current);
            self.changed_at = now;
        }
        self.quiet
            .is_some_and(|quiet| now.duration_since(self.changed_at) >= quiet)
    }
}

#[cfg(test)]
#[path = "pane_tests.rs"]
mod tests;
