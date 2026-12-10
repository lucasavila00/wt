use anyhow::{Context, Result};
use clap::Parser;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use wt_agent_tool_gateway::{Gateway, CONTROL_SOCKET};
use wt_world::WorldId;

#[derive(Debug, Parser)]
#[command(name = "wt-agent-tool-gateway")]
struct Cli {
    #[arg(long, default_value = CONTROL_SOCKET)]
    control_socket: PathBuf,
    #[arg(long, value_parser = parse_transport_socket)]
    transport_socket: Vec<(WorldId, PathBuf)>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("wt-agent-tool-gateway: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let Cli {
        control_socket,
        transport_socket,
    } = Cli::parse();
    let gateway = Gateway::open();
    for (world_id, path) in transport_socket {
        let gateway = gateway.clone();
        std::thread::spawn(move || serve_transport(gateway, world_id, path));
    }
    serve_control(gateway, &control_socket)
}

fn serve_control(gateway: Gateway, control_socket: &Path) -> Result<()> {
    if let Some(parent) = control_socket.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    match fs::remove_file(control_socket) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("remove stale {}", control_socket.display()))
        }
    }
    let listener = UnixListener::bind(control_socket)
        .with_context(|| format!("bind {}", control_socket.display()))?;
    fs::set_permissions(control_socket, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("set permissions on {}", control_socket.display()))?;
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let gateway = gateway.clone();
                std::thread::spawn(move || {
                    if let Err(error) = gateway.handle_control(stream) {
                        eprintln!("wt-agent-tool-gateway: control: {error:#}");
                    }
                });
            }
            Err(error) => eprintln!("wt-agent-tool-gateway: accept control: {error}"),
        }
    }
    Ok(())
}

fn serve_transport(gateway: Gateway, world_id: WorldId, path: PathBuf) {
    if let Some(parent) = path.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            eprintln!(
                "wt-agent-tool-gateway: create {}: {error}",
                parent.display()
            );
            return;
        }
    }
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            eprintln!(
                "wt-agent-tool-gateway: remove stale {}: {error}",
                path.display()
            );
            return;
        }
    }
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("wt-agent-tool-gateway: bind {}: {error}", path.display());
            return;
        }
    };
    if let Err(error) = fs::set_permissions(&path, fs::Permissions::from_mode(0o600)) {
        eprintln!(
            "wt-agent-tool-gateway: set permissions on {}: {error}",
            path.display()
        );
        return;
    }
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let gateway = gateway.clone();
                std::thread::spawn(move || {
                    if let Err(error) = gateway.handle_transport(stream, world_id) {
                        eprintln!("wt-agent-tool-gateway: transport: {error:#}");
                    }
                });
            }
            Err(error) => eprintln!("wt-agent-tool-gateway: accept transport: {error}"),
        }
    }
}

fn parse_transport_socket(value: &str) -> Result<(WorldId, PathBuf), String> {
    let (world_id, path) = value
        .split_once('=')
        .ok_or_else(|| "expected WORLD_ID=PATH".to_owned())?;
    let world_id = world_id
        .parse::<uuid::Uuid>()
        .map_err(|error| format!("invalid world ID: {error}"))?
        .into();
    Ok((world_id, PathBuf::from(path)))
}
