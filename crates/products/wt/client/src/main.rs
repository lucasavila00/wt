use anyhow::{bail, Context as _, Result};
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Command as ProcessCommand;
use wt_client::config::ContextKind;
use wt_client::config::{ClientConfig, Context};
use wt_client::inventory::{self, ContextWorld};
use wt_client::remote::{self, Access};
use wt_client::transport::ContextError;
use wt_control_protocol::{ApiRequest, Operation, Response};

mod code;
mod create;
mod git_author;
mod pane;
mod progress_toast;
mod shell;

const TEST_SERVER_WARNING: &str = "WARNING: WT E2E TEST SERVER — test fixtures are installed.";
#[cfg(test)]
use git_author::{parse_git_config_value, required_git_config_error};

/// What an agent or script needs to drive `wt` without the TUI.
const GUIDE: &str = "\
A world is a KVM virtual machine with its own disk, reached over SSH as user
`wt`. It keeps its disk until `wt rm`. Inside it you have passwordless sudo,
git, Byobu and tmux; install anything else you need.

Names:
  World names are 1-63 lowercase letters, digits and hyphens, unique on the
  server. Commands take `WORLD` or `CONTEXT.WORLD` (`wt ls` shows both).

Scripting:
  wt new NAME --json            Create (default 2 vCPU, 4096 MiB, 32 GiB) and
                                print the world as JSON; takes a few minutes.
  wt ls --json                  Every world: name, target, status, ssh_alias.
  wt exec NAME -- CMD ARGS...   Run CMD in the guest home; exits with CMD's
                                status, or 255 when wt or SSH failed first.
                                Use `sh -c '...'` for pipes, `~` or `$VARS`.
  wt cp [-r] SRC... DEST        Copy files; the world side is NAME:PATH.
  wt rm NAME                    Delete the world and its disk. Irreversible.
  ssh CONTEXT.NAME-direct       Plain OpenSSH after `wt sync`.
  Without a terminal, `wt new` never attaches; --json output is stable.

Worlds inside worlds:
  `wt` is preinstalled in every world with one context, `host`. There it
  creates, lists, runs commands in and deletes only the worlds this world
  created; deleting a world also deletes every world it created. Create one
  when work needs its own machine; otherwise run programs side by side in
  this world's Byobu windows. From inside a world, `wt pane` sees only the
  panes of worlds this world created, not this world's own panes; an empty
  `wt pane ls` there does not mean nothing is running in this world. This
  world's own panes are seen from the workstation or in its Byobu session.

Running subagents:
  wt pane new NAME --cwd repo -- opencode     Start a program in a Byobu
                                              window; prints WORLD:%ID.
  wt pane send TARGET --enter TEXT            Type a one-line message; --show
                                                waits for its effect and prints
                                                the changed screen.
  wt pane wait TARGET --until RE --quiet N    Wait for it, print the screen.
  wt pane show TARGET [--json]                Its screen right now; --json adds the
                                              cursor position and styled_lines, so a
                                              moved highlight/cursor is visible.
  wt pane kill TARGET                         Close it.
  Long waits belong in a background task/subagent, not the coordinator's
  main session: keep coordinating and collect the screen when it finishes.
  Read history with the agent's own tools over `wt exec`. `wt skill` prints
  the full guide to coordinating subagents.

Run `wt help COMMAND` for each command's options.";

#[derive(Debug, Parser)]
#[command(
    name = "wt",
    version = wt_control_protocol::BUILD_DESCRIPTION,
    about = "Create and use isolated development worlds (KVM virtual machines).",
    after_help = GUIDE
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a world and wait until it accepts SSH.
    New {
        name: String,
        /// Context for the world; required when several are configured.
        #[arg(long)]
        context: Option<String>,
        /// Virtual CPUs.
        #[arg(long)]
        vcpus: Option<u32>,
        /// Memory in MiB.
        #[arg(long, value_name = "MIB")]
        memory: Option<u64>,
        /// Disk size in GiB.
        #[arg(long, value_name = "GIB")]
        disk: Option<u64>,
        /// Do not open SSH after creation.
        #[arg(long)]
        no_attach: bool,
        /// Print the created world as JSON instead of attaching.
        #[arg(long)]
        json: bool,
    },
    /// List worlds across every configured context.
    Ls {
        /// Print worlds as a JSON array.
        #[arg(long)]
        json: bool,
    },
    /// Remove a world.
    Rm { name: String },
    /// Change a world's name without changing its identity or disk.
    Rename { name: String, new_name: String },
    /// Start a stopped world.
    Start {
        name: String,
        /// Print the world as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Stop a guest.
    Stop {
        name: String,
        /// Print the world as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Run a command in a world and exit with its status (255 when wt or
    /// SSH fails before the command runs).
    Exec {
        /// Allocate a terminal for interactive commands.
        #[arg(short = 't', long)]
        tty: bool,
        /// Guest directory to run in; `~/` is the guest home.
        #[arg(long, value_name = "DIR")]
        cwd: Option<String>,
        /// Set an environment variable for the command.
        #[arg(long, value_name = "KEY=VALUE", value_parser = wt_client::remote::parse_env)]
        env: Vec<(String, String)>,
        /// World as `WORLD` or `CONTEXT.WORLD`.
        name: String,
        /// Command and arguments, after `--`.
        #[arg(last = true, required = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Copy files between the workstation and a world, preserving modes.
    Cp {
        /// Copy directories recursively.
        #[arg(short = 'r', long)]
        recursive: bool,
        /// Sources, then the destination; the world side is `[CONTEXT.]WORLD:PATH`.
        #[arg(required = true, num_args = 2.., value_name = "SRC... DEST")]
        paths: Vec<String>,
    },
    /// Open a world in VS Code Remote-SSH.
    Code { name: String },
    /// Synchronize SSH aliases and connect to a world.
    Ssh { name: String },
    /// Open the persistent world terminal workspace.
    Shell,
    /// Update managed OpenSSH inventory.
    Sync,
    /// Show client and configured server build identities.
    Diagnostics,
    /// Start, watch, steer, wait for and stop programs in world panes.
    Pane {
        #[command(subcommand)]
        command: pane::PaneCommand,
    },
    /// Print the skill that teaches an agent to coordinate subagents with wt.
    Skill,
}

/// The coordinator skill, also installed in every world.
const SKILL: &str = include_str!("../../../../../assets/skills/wt-coordinator/SKILL.md");

fn main() {
    let command = Cli::parse().command;
    let failure_code = if matches!(command, Command::Exec { .. }) {
        EXEC_FAILURE
    } else {
        1
    };
    match run(command) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("wt: {error:#}");
            std::process::exit(failure_code);
        }
    }
}

/// Exit status of `wt exec` when the command could not run, matching
/// OpenSSH's own connection-failure status.
const EXEC_FAILURE: i32 = 255;

fn run(command: Command) -> Result<i32> {
    if matches!(command, Command::Skill) {
        print!("{SKILL}");
        return Ok(0);
    }
    let config = ClientConfig::load()?;
    let test_server = local_test_server(&config);
    if test_server {
        eprintln!("{TEST_SERVER_WARNING}");
    }
    match command {
        Command::New {
            name,
            context,
            vcpus,
            memory,
            disk,
            no_attach,
            json,
        } => {
            let created = create::headless::run(
                &config,
                create::headless::Request {
                    name,
                    context,
                    vcpus,
                    memory_mib: memory,
                    disk_gib: disk,
                },
            )?;
            warn_if_sync_skipped(&config)?;
            let context = created.context;
            let world = created.world;
            if json {
                print_json(&world_json(&context, &world, None, None))?;
                return Ok(0);
            }
            println!(
                "{}.{}\t{}\t{}",
                context,
                world.name,
                world.status,
                world.guest_ip.as_deref().unwrap_or("-")
            );
            let ssh = world
                .ssh
                .as_ref()
                .context("created world has no SSH endpoint")?;
            println!("\nDirect: ssh {}.{}-direct", context, world.name);
            println!("Endpoint: {}@{}:{}", ssh.user, ssh.host, ssh.port);
            let attach =
                !no_attach && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            if !attach {
                return Ok(0);
            }
            println!("Opening: ssh {}.{}", context, world.name);
            std::io::stdout().flush()?;
            let target = format!("{}.{}", context, world.name);
            return Err(ProcessCommand::new("ssh").arg(&target).exec())
                .with_context(|| format!("exec ssh {target}"));
        }
        Command::Ls { json } => {
            let report = inventory::list_all(&config);
            if report.failures.len() == config.contexts.len() {
                return Err(context_failures(
                    "could not list worlds because every context failed",
                    &report.failures,
                    None,
                ));
            }
            if json {
                let worlds = report
                    .worlds
                    .iter()
                    .map(|item| {
                        world_json(
                            &item.context,
                            &item.world,
                            item.disk_usage_bytes,
                            item.created_by.as_deref(),
                        )
                    })
                    .collect::<Vec<_>>();
                print_json(&worlds)?;
            } else {
                print!("{}", format_worlds(&report.worlds));
            }
            std::io::stdout().flush()?;
            if report.failures.is_empty() {
                wt_client::ssh::sync(&config, &report.worlds)?;
            } else {
                print_context_warnings(&report.failures);
                eprintln!(
                    "warning: SSH inventory was not updated because the complete world list is unavailable"
                );
            }
        }
        Command::Rm { name } => {
            let (context, world_name) = resolve_operation_target(&config, &name)?;
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::GetWorld {
                    name: world_name.clone(),
                }),
            )?;
            let Response::World { world } = response else {
                bail!("helper returned the wrong response while resolving delete");
            };
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::DeleteWorld {
                    world_id: world.world_id,
                }),
            )?;
            let Response::WorldDeleted { .. } = response else {
                bail!("helper returned the wrong response to delete");
            };
            warn_if_sync_skipped(&config)?;
            println!("removed {}.{}", context.name, world_name);
        }
        Command::Rename { name, new_name } => {
            let (context, world_name) = resolve_operation_target(&config, &name)?;
            let old_name = world_name.clone();
            let new_name = wt_control_protocol::WorldName::parse(new_name)?;
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::GetWorld {
                    name: world_name.clone(),
                }),
            )?;
            let Response::World { world } = response else {
                bail!("helper returned the wrong response while resolving rename");
            };
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::RenameWorld {
                    world_id: world.world_id,
                    new_name: new_name.clone(),
                }),
            )?;
            let Response::World { world } = response else {
                bail!("helper returned the wrong response to rename");
            };
            warn_if_sync_skipped(&config)?;
            println!("renamed {}.{} to {}", context.name, old_name, world.name);
        }
        Command::Start { name, json } => {
            let (context, world_name) = resolve_operation_target(&config, &name)?;
            let world = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::GetWorld {
                    name: world_name.clone(),
                }),
            )?;
            let Response::World { world } = world else {
                bail!("helper returned the wrong response while resolving start");
            };
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::StartWorld {
                    world_id: world.world_id,
                }),
            )?;
            let Response::World { world } = response else {
                bail!("helper returned the wrong response to start");
            };
            warn_if_sync_skipped(&config)?;
            if json {
                print_json(&world_json(&context.name, &world, None, None))?;
            } else {
                println!("started {}.{} ({})", context.name, world_name, world.status);
            }
        }
        Command::Stop { name, json } => {
            let (context, world_name) = resolve_operation_target(&config, &name)?;
            let world = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::GetWorld {
                    name: world_name.clone(),
                }),
            )?;
            let Response::World { world } = world else {
                bail!("helper returned the wrong response while resolving stop");
            };
            let response = wt_client::transport::call(
                context,
                &ApiRequest::new(Operation::StopWorld {
                    world_id: world.world_id,
                }),
            )?;
            let Response::World { world } = response else {
                bail!("helper returned the wrong response to stop");
            };
            warn_if_sync_skipped(&config)?;
            if json {
                print_json(&world_json(&context.name, &world, None, None))?;
            } else {
                println!("stopped {}.{} ({})", context.name, world_name, world.status);
            }
        }
        Command::Code { name } => code::open(&config, &name)?,
        Command::Ssh { name } => wt_client::connection::ssh(&config, &name)?,
        Command::Shell => shell::run(&config, test_server)?,
        Command::Sync => {
            let path = sync_complete_inventory(&config)?;
            println!("updated {}", path.display());
        }
        Command::Exec {
            tty,
            cwd,
            env,
            name,
            command,
        } => {
            let (context, world) = resolve_world(&config, &name)?;
            let access = Access::new(context, &world)?;
            let request = remote::ExecRequest {
                tty,
                cwd,
                env,
                command,
            };
            return remote::run("ssh", &remote::exec_args(&access, &request));
        }
        Command::Cp { recursive, paths } => {
            let (destination, sources) = paths.split_last().expect("clap requires two paths");
            let plan = remote::CopyPlan::new(sources, destination)?;
            let (context, world) = resolve_world(&config, &plan.target)?;
            let access = Access::new(context, &world)?;
            return remote::run("scp", &remote::copy_args(&access, &plan, recursive));
        }
        Command::Diagnostics => print_diagnostics(&config),
        Command::Pane { command } => return pane::run(&config, command),
        Command::Skill => unreachable!("handled before loading the configuration"),
    }
    Ok(0)
}

/// Resolves `target` like the lifecycle commands and reads the world's
/// current SSH access from its context.
fn resolve_world<'a>(
    config: &'a ClientConfig,
    target: &str,
) -> Result<(&'a Context, wt_control_protocol::World)> {
    let (context, name) = resolve_operation_target(config, target)?;
    let response =
        wt_client::transport::call(context, &ApiRequest::new(Operation::GetWorld { name }))?;
    let Response::World { world } = response else {
        bail!("helper returned the wrong response while resolving {target}");
    };
    Ok((context, *world))
}

/// Stable machine-readable world record for `--json` output.
#[derive(Debug, Serialize)]
struct WorldJson<'a> {
    context: &'a str,
    name: &'a str,
    target: String,
    world_id: &'a wt_control_protocol::WorldId,
    status: wt_control_protocol::WorldStatus,
    vcpus: u32,
    memory_mib: u64,
    disk_gib: u64,
    disk_usage_bytes: Option<u64>,
    guest_ip: Option<&'a str>,
    last_error: Option<&'a str>,
    ssh_alias: Option<String>,
    created_by: Option<&'a str>,
}

fn world_json<'a>(
    context: &'a str,
    world: &'a wt_control_protocol::World,
    disk_usage_bytes: Option<u64>,
    created_by: Option<&'a str>,
) -> WorldJson<'a> {
    let target = format!("{context}.{}", world.name);
    let has_ssh = matches!(
        world.status,
        wt_control_protocol::WorldStatus::Running | wt_control_protocol::WorldStatus::Error
    ) && world.ssh.is_some();
    WorldJson {
        context,
        name: world.name.as_str(),
        ssh_alias: has_ssh.then(|| format!("{target}-direct")),
        target,
        world_id: &world.world_id,
        status: world.status,
        vcpus: world.vcpus,
        memory_mib: world.memory_mib,
        disk_gib: world.disk_gib,
        disk_usage_bytes,
        guest_ip: world.guest_ip.as_deref(),
        last_error: world.last_error.as_deref(),
        created_by,
    }
}

fn print_json(value: &impl Serialize) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}

fn local_test_server(config: &ClientConfig) -> bool {
    config
        .contexts
        .iter()
        .filter(|context| matches!(context.kind, ContextKind::BareMetalLocal))
        .any(|context| {
            wt_client::transport::server_info(context)
                .map(|(test_server, _)| test_server)
                .unwrap_or(false)
        })
}

fn print_diagnostics(config: &ClientConfig) {
    let client = wt_control_protocol::BuildIdentity::current();
    println!("client\t{client}");
    for context in &config.contexts {
        match wt_client::transport::server_info(context) {
            Ok((_, server)) => {
                let status = build_status(&client, &server);
                println!("{}\t{}\t{status}", context.name, server);
            }
            Err(error) => println!("{}\tunavailable: {error}", context.name),
        }
    }
}

fn build_status(
    client: &wt_control_protocol::BuildIdentity,
    server: &wt_control_protocol::BuildIdentity,
) -> &'static str {
    if client == server {
        "match"
    } else {
        "MISMATCH"
    }
}

fn format_worlds(worlds: &[ContextWorld]) -> String {
    let mut rows = Vec::with_capacity(worlds.len() + 1);
    rows.push([
        "CONTEXT".to_owned(),
        "NAME".to_owned(),
        "STATUS".to_owned(),
        "RESOURCES".to_owned(),
        "DETAIL".to_owned(),
    ]);
    rows.extend(worlds.iter().map(|item| {
        let world = &item.world;
        [
            item.context.clone(),
            world.name.to_string(),
            world.status.to_string(),
            inventory::format_resources(world, item.disk_usage_bytes),
            inventory::format_detail(item),
        ]
    }));

    let mut widths = [0; 4];
    for row in &rows {
        for (width, value) in widths.iter_mut().zip(row) {
            *width = (*width).max(value.chars().count());
        }
    }

    let mut output = String::new();
    for row in rows {
        writeln!(
            output,
            "{:<context_width$}  {:<name_width$}  {:<status_width$}  {:<resources_width$}  {}",
            row[0],
            row[1],
            row[2],
            row[3],
            row[4],
            context_width = widths[0],
            name_width = widths[1],
            status_width = widths[2],
            resources_width = widths[3],
        )
        .expect("writing to a String cannot fail");
    }
    output
}

fn required_context<'a>(config: &'a ClientConfig, name: &str) -> Result<&'a Context> {
    config
        .context(name)
        .ok_or_else(|| anyhow::anyhow!("unknown context: {name}"))
}

fn resolve_operation_target<'a>(
    config: &'a ClientConfig,
    target: &str,
) -> Result<(&'a Context, wt_control_protocol::WorldName)> {
    let (qualified_context, world_name) = inventory::parse_target(config, target)?;
    if let Some(context) = qualified_context {
        return Ok((context, world_name));
    }
    if config.contexts.len() == 1 {
        return Ok((&config.contexts[0], world_name));
    }

    let report = inventory::list_all(config);
    if !report.failures.is_empty() {
        return Err(context_failures(
            &format!("cannot safely resolve {target:?} while a context is unavailable"),
            &report.failures,
            Some("use a qualified name such as `context.world` to contact one context directly"),
        ));
    }
    let selected = inventory::resolve(&report.worlds, target)?;
    let context = required_context(config, &selected.context)?;
    Ok((context, selected.world.name.clone()))
}

fn warn_if_sync_skipped(config: &ClientConfig) -> Result<()> {
    let report = inventory::list_all(config);
    if report.failures.is_empty() {
        wt_client::ssh::sync(config, &report.worlds)?;
    } else {
        print_context_warnings(&report.failures);
        eprintln!(
            "warning: SSH inventory was not updated because the complete world list is unavailable"
        );
    }
    Ok(())
}

fn sync_complete_inventory(config: &ClientConfig) -> Result<PathBuf> {
    let report = inventory::list_all(config);
    if !report.failures.is_empty() {
        return Err(context_failures(
            "SSH inventory was not updated because the complete world list is unavailable",
            &report.failures,
            None,
        ));
    }
    wt_client::ssh::sync(config, &report.worlds)
}

fn print_context_warnings(failures: &[ContextError]) {
    for failure in failures {
        eprint!("{}", failure.diagnostic("warning"));
    }
}

fn context_failures(summary: &str, failures: &[ContextError], hint: Option<&str>) -> anyhow::Error {
    let mut message = summary.to_owned();
    for failure in failures {
        write!(message, "\n\n{}", failure.diagnostic("error").trim_end())
            .expect("writing to a String cannot fail");
    }
    if let Some(hint) = hint {
        write!(message, "\n\nhint: {hint}").expect("writing to a String cannot fail");
    }
    anyhow::Error::msg(message)
}

#[cfg(test)]
mod tests;
