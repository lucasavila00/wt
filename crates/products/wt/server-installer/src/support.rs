//! Host setup helpers used by the WT server installer.

use anyhow::{bail, Context, Result};
use nix::unistd::{Group, Uid, User};
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use wt_server::{SERVER_HOME, SERVER_USER};

macro_rules! cmd {
    ($program:expr $(, $argument:expr)* $(,)?) => {{
        let mut command = ::std::process::Command::new($program);
        $(command.arg($argument);)*
        command
    }};
}
pub(crate) use cmd;

pub(crate) trait Runner {
    fn output(&self, command: Command) -> Result<Output>;

    fn run(&self, command: Command, action: &str) -> Result<()> {
        let output = self.output(command)?;
        if output.status.success() {
            return Ok(());
        }
        bail!(
            "{action}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
    }

    fn text(&self, command: Command, action: &str) -> Result<String> {
        let output = self.output(command)?;
        if !output.status.success() {
            bail!(
                "{action}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        String::from_utf8(output.stdout).with_context(|| format!("decode output from {action}"))
    }

    fn run_script(&self, script: &[u8], args: &[&str], action: &str) -> Result<()> {
        run_shell(Command::new("/bin/sh"), script, args, action)
    }

    /// Runs a script as `wt`, for host state that `wt` must own.
    fn run_script_as_wt(&self, script: &[u8], args: &[&str], action: &str) -> Result<()> {
        run_shell(as_wt(Command::new("/bin/sh")), script, args, action)
    }
}

fn run_shell(mut shell: Command, script: &[u8], args: &[&str], action: &str) -> Result<()> {
    let mut child = shell
        .args(["-s", "--"])
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .context("start /bin/sh")?;
    child
        .stdin
        .take()
        .context("open /bin/sh stdin")?
        .write_all(script)
        .context("write shell script")?;
    let status = child.wait().context("wait for /bin/sh")?;
    if !status.success() {
        bail!("{action}: script exited with {status}");
    }
    Ok(())
}

/// The installer runs as root, started by an administrator with `sudo`; the
/// `wt` account itself has no sudo rights.
pub(crate) fn require_root() -> Result<()> {
    if !Uid::effective().is_root() {
        bail!("run the installer as root: sudo from an administrator account");
    }
    Ok(())
}

/// Wraps a command to run as `wt` in the same directory, with `wt`'s rustup
/// toolchain on PATH.
pub(crate) fn as_wt(command: Command) -> Command {
    let mut wrapped = Command::new("runuser");
    wrapped
        .args(["-u", SERVER_USER, "--", "env"])
        .arg(format!("HOME={SERVER_HOME}"))
        .arg(format!(
            "PATH={SERVER_HOME}/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
        ))
        .arg(command.get_program())
        .args(command.get_args());
    if let Some(directory) = command.get_current_dir() {
        wrapped.current_dir(directory);
    }
    wrapped
}

pub(crate) struct SystemRunner;

impl Runner for SystemRunner {
    fn output(&self, mut command: Command) -> Result<Output> {
        let program = command.get_program().to_string_lossy().into_owned();
        command.output().with_context(|| format!("run {program}"))
    }

    fn run(&self, mut command: Command, action: &str) -> Result<()> {
        let program = command.get_program().to_string_lossy().into_owned();
        let status = command.status().with_context(|| format!("run {program}"))?;
        if !status.success() {
            bail!("{action}: command exited with {status}");
        }
        Ok(())
    }
}

pub(crate) fn require_root_file(path: &Path, mode: u32) -> Result<()> {
    require_named_file(path, "root", "root", mode)
}

pub(crate) fn require_named_file(path: &Path, owner: &str, group: &str, mode: u32) -> Result<()> {
    let uid = User::from_name(owner)
        .with_context(|| format!("look up user {owner}"))?
        .with_context(|| format!("required user does not exist: {owner}"))?
        .uid;
    let gid = Group::from_name(group)
        .with_context(|| format!("look up group {group}"))?
        .with_context(|| format!("required group does not exist: {group}"))?
        .gid;
    let metadata =
        fs::symlink_metadata(path).with_context(|| format!("inspect {}", path.display()))?;
    if !metadata.is_file()
        || metadata.uid() != uid.as_raw()
        || metadata.gid() != gid.as_raw()
        || metadata.mode() & 0o7777 != mode
    {
        bail!(
            "file drift at {}: expected {owner}:{group}, mode={mode:04o}",
            path.display(),
        );
    }
    Ok(())
}

pub(crate) fn install_file(
    runner: &impl Runner,
    source: &Path,
    destination: &Path,
    mode: u32,
) -> Result<()> {
    install_file_owned(runner, source, destination, "root", "root", mode)
}

pub(crate) fn install_file_owned(
    runner: &impl Runner,
    source: &Path,
    destination: &Path,
    owner: &str,
    group: &str,
    mode: u32,
) -> Result<()> {
    runner.run(
        cmd!(
            "install",
            "-o",
            owner,
            "-g",
            group,
            "-m",
            format!("{mode:04o}"),
            source,
            destination,
        ),
        "install file",
    )
}

pub(crate) fn move_file(runner: &impl Runner, source: &Path, destination: &Path) -> Result<()> {
    runner.run(
        cmd!("mv", "--", source, destination),
        "publish installed file",
    )
}
