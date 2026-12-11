//! Non-interactive guest access for `wt exec` and `wt cp`.
//!
//! Commands run through OpenSSH with options derived from the world's own SSH
//! access record, so they contact only the world's context and do not depend
//! on the managed inventory being current.

use crate::config::{Context, ContextKind};
use crate::ssh::{append_known_host, guest_settings, ssh_quote};
use anyhow::{bail, Context as _, Result};
use std::io::Write as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tempfile::NamedTempFile;
use wt_control_protocol::{World, WorldStatus};

/// OpenSSH options and a pinned known-hosts file for one world.
pub struct Access {
    /// Holds the world's pinned host keys for the lifetime of the command.
    _known_hosts: NamedTempFile,
    options: Vec<String>,
    destination: String,
}

impl Access {
    pub fn new(context: &Context, world: &World) -> Result<Self> {
        let target = format!("{}.{}", context.name, world.name);
        let ssh = match (&world.status, &world.ssh) {
            (WorldStatus::Running | WorldStatus::Error, Some(ssh)) => ssh,
            (WorldStatus::Stopped, _) => {
                bail!("world {target} is stopped; run `wt start {target}`")
            }
            (status, _) => bail!("world {target} has no SSH access in status {status}"),
        };
        if ssh.host_keys.is_empty() {
            bail!("world {target} has incomplete SSH host keys");
        }
        let mut known_hosts = String::new();
        for key in &ssh.host_keys {
            append_known_host(&mut known_hosts, &target, key, world)?;
        }
        let mut file = tempfile::Builder::new()
            .prefix("wt-known-hosts-")
            .tempfile()
            .context("create temporary known-hosts file")?;
        file.write_all(known_hosts.as_bytes())
            .and_then(|()| file.flush())
            .context("write temporary known-hosts file")?;

        let mut settings = guest_settings(context, ssh, &target, &ssh_quote(file.path()))?;
        if matches!(
            context.kind,
            ContextKind::BareMetalLocal | ContextKind::ParentWorld
        ) {
            settings.push(("ProxyJump", "none".to_owned()));
        }
        settings.push(("RemoteCommand", "none".to_owned()));
        let options = settings
            .into_iter()
            .flat_map(|(key, value)| ["-o".to_owned(), format!("{key}={value}")])
            .collect();
        Ok(Self {
            _known_hosts: file,
            options,
            destination: format!("{target}-direct"),
        })
    }
}

/// What `wt exec` runs in the guest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecRequest {
    pub tty: bool,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub command: Vec<String>,
}

/// Arguments for `ssh` that run `request` in the guest.
pub fn exec_args(access: &Access, request: &ExecRequest) -> Vec<String> {
    let mut args = vec![if request.tty { "-tt" } else { "-T" }.to_owned()];
    args.extend(access.options.iter().cloned());
    args.push("--".to_owned());
    args.push(access.destination.clone());
    args.push(remote_command(request));
    args
}

/// The guest shell command line for `request`, with every value quoted.
pub fn remote_command(request: &ExecRequest) -> String {
    let mut parts = Vec::new();
    if let Some(cwd) = &request.cwd {
        parts.push(format!("cd -- {}", home_path(cwd)));
    }
    for (key, value) in &request.env {
        parts.push(format!("export {key}={}", shell_quote(value)));
    }
    let command = request
        .command
        .iter()
        .map(|argument| shell_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    parts.push(command);
    parts.join(" && ")
}

/// Parses a `KEY=VALUE` pair whose key is a valid shell variable name.
pub fn parse_env(value: &str) -> Result<(String, String), String> {
    let (key, value) = value
        .split_once('=')
        .ok_or_else(|| format!("expected KEY=VALUE, got {value:?}"))?;
    let mut chars = key.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric());
    if !valid {
        return Err(format!("invalid environment variable name {key:?}"));
    }
    Ok((key.to_owned(), value.to_owned()))
}

/// One `wt cp` operand: a local path or `[CONTEXT.]WORLD:PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operand {
    Local(String),
    World { target: String, path: String },
}

impl Operand {
    /// Like scp, a colon before any slash marks the world side; prefix a
    /// local path containing a colon with `./`.
    pub fn parse(value: &str) -> Self {
        match value.split_once(':') {
            Some((target, path)) if !target.is_empty() && !target.contains('/') => Self::World {
                target: target.to_owned(),
                path: path.to_owned(),
            },
            _ => Self::Local(value.to_owned()),
        }
    }
}

/// A validated copy between the workstation and exactly one world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyPlan {
    pub target: String,
    pub upload: bool,
    pub sources: Vec<String>,
    pub destination: String,
}

impl CopyPlan {
    pub fn new(sources: &[String], destination: &str) -> Result<Self> {
        let sources: Vec<_> = sources.iter().map(|value| Operand::parse(value)).collect();
        let (target, upload, destination) = match Operand::parse(destination) {
            Operand::World { target, path } => (target, true, path),
            Operand::Local(path) => {
                let Some(Operand::World { target, .. }) = sources.first() else {
                    bail!("one side of `wt cp` must be a world path such as WORLD:PATH");
                };
                (target.clone(), false, path)
            }
        };
        let mut paths = Vec::with_capacity(sources.len());
        for source in sources {
            match (source, upload) {
                (Operand::Local(path), true) => paths.push(path),
                (
                    Operand::World {
                        target: other,
                        path,
                    },
                    false,
                ) if other == target => {
                    paths.push(path);
                }
                (Operand::World { .. }, true) => {
                    bail!("`wt cp` copies between the workstation and one world; sources must be local when the destination is a world")
                }
                (Operand::World { target: other, .. }, false) => {
                    bail!("`wt cp` copies from one world at a time; got {target:?} and {other:?}")
                }
                (Operand::Local(path), false) => {
                    bail!("source {path:?} is local but the destination is local too; use WORLD:PATH for the world side")
                }
            }
        }
        Ok(Self {
            target,
            upload,
            sources: paths,
            destination,
        })
    }
}

/// Arguments for `scp` that perform `plan` through `access`.
pub fn copy_args(access: &Access, plan: &CopyPlan, recursive: bool) -> Vec<String> {
    let remote = |path: &str| format!("{}:{path}", access.destination);
    let mut args = vec!["-p".to_owned()];
    if recursive {
        args.push("-r".to_owned());
    }
    args.extend(access.options.iter().cloned());
    args.push("--".to_owned());
    if plan.upload {
        args.extend(plan.sources.iter().cloned());
        args.push(remote(&plan.destination));
    } else {
        args.extend(plan.sources.iter().map(|path| remote(path)));
        args.push(plan.destination.clone());
    }
    args
}

/// Runs `command` in the guest with `input` on stdin and returns its
/// standard output; a failure carries the command's standard error.
pub fn output(access: &Access, command: Vec<String>, input: &[u8]) -> Result<String> {
    let request = ExecRequest {
        command,
        ..ExecRequest::default()
    };
    let mut child = Command::new("ssh")
        .args(exec_args(access, &request))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("start ssh")?;
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(input)
        .context("send input to the world")?;
    let output = child.wait_with_output().context("wait for ssh")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    String::from_utf8(output.stdout).context("world output is not UTF-8")
}

/// Runs `program` to completion and returns its exit code, or 128 plus the
/// signal number when it was killed. Terminal interrupts reach the child
/// directly; `wt` survives them so it can clean up and report the status.
pub fn run(program: &str, args: &[String]) -> Result<i32> {
    let interrupted = Arc::new(AtomicBool::new(false));
    let mut registered = Vec::new();
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGQUIT] {
        registered.push(
            signal_hook::flag::register(signal, Arc::clone(&interrupted))
                .context("install interrupt handler")?,
        );
    }
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("start {program}"));
    for id in registered {
        signal_hook::low_level::unregister(id);
    }
    let status = status?;
    Ok(status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(1))
}

fn home_path(path: &str) -> String {
    match path {
        "~" => "\"$HOME\"".to_owned(),
        _ => match path.strip_prefix("~/") {
            Some(rest) => format!("\"$HOME\"/{}", shell_quote(rest)),
            None => shell_quote(path),
        },
    }
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests;
