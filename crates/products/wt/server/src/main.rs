use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::Path;
use std::time::Duration;
use wt_control_protocol::{ApiError, ApiRequest, ApiResponse, ErrorCode};
use wt_libvirt_kvm::LibvirtProvider;
use wt_server::config::StateConfig;
use wt_server::daemon::{self, CONTROL_SOCKET_PATH};
use wt_server::operations::Operations;
use wt_server::service::Service;
use wt_server::ServerConfig;
use wt_workload_registry::Store;

#[derive(Debug, Parser)]
#[command(name = "wts", version = wt_control_protocol::BUILD_DESCRIPTION)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Forward one JSON request on stdin to the local wt-server daemon.
    Api,
    /// Run the long-lived WT control-plane service.
    Serve,
}

#[allow(dead_code)]
fn main() {
    if let Err(error) = run_from(std::env::args_os()) {
        eprintln!("wt-server: {error:#}");
        std::process::exit(1);
    }
}

pub fn run_from(
    args: impl IntoIterator<Item = impl Into<std::ffi::OsString> + Clone>,
) -> Result<()> {
    match Cli::parse_from(args).command {
        Command::Api => run_api(),
        Command::Serve => run_server(),
    }
}

fn run_api() -> Result<()> {
    let config = ServerConfig::load_from(Path::new(wt_server::SERVER_CONFIG_PATH))
        .map_err(anyhow::Error::msg)?;
    reject_remote_test_server(
        config.test_server,
        std::env::var_os("SSH_CONNECTION").is_some(),
    )?;
    daemon::proxy(
        Path::new(CONTROL_SOCKET_PATH),
        std::io::stdin().lock(),
        std::io::stdout().lock(),
    )
}

fn reject_remote_test_server(test_server: bool, open_ssh: bool) -> Result<()> {
    if test_server && open_ssh {
        anyhow::bail!("WT test server refuses remote OpenSSH clients");
    }
    Ok(())
}

fn run_server() -> Result<()> {
    wt_server::validate_process_identity().map_err(anyhow::Error::msg)?;
    let server_config = ServerConfig::load().map_err(anyhow::Error::msg)?;
    wt_server::validate_shared_roots().map_err(anyhow::Error::msg)?;
    wt_server::shared_files::publish_and_watch()?;
    let owner = wt_server::SERVER_USER.to_owned();
    eprintln!(
        "wt-server starting: {}",
        wt_control_protocol::BuildIdentity::current()
    );
    let state = StateConfig::from_env().map_err(anyhow::Error::msg)?;
    let store = Store::open(&state.database_path()).context("open instance registry")?;
    store
        .reconcile_interrupted()
        .context("reconcile interrupted operations at startup")?;
    let operations = Operations::default();
    let capacity_limit = wt_workload_registry::CapacityConfig::load()
        .map_err(anyhow::Error::msg)?
        .limits;
    let test_server = server_config.test_server;
    let identity = wt_server::server_identity().map_err(anyhow::Error::msg)?;
    let provider =
        LibvirtProvider::new(server_config.machine_config(identity)).map_err(anyhow::Error::msg)?;
    let world_resolver = provider.clone();
    let host_config = server_config.host_config(identity);
    let guest_worker = wt_guest::host::Worker::new(
        provider,
        Duration::from_secs(server_config.guest.readiness_timeout_seconds),
        host_config,
    )
    .map_err(anyhow::Error::msg)?;
    let worker = guest_worker;
    let gateway = open_gateway()?;
    let control_resolver = world_resolver.clone();
    wt_observation::start_vsock(
        gateway.clone(),
        server_config.observation.vsock_port,
        move |cid| {
            world_resolver
                .world_id_for_vsock_cid(cid)
                .map_err(anyhow::Error::msg)
        },
    )?;
    create_world_keys_dir(&state.world_keys_dir())?;
    let context = std::sync::Arc::new(DaemonContext {
        state,
        operations,
        worker,
        gateway,
        capacity_limit,
        test_server,
    });

    let world_context = std::sync::Arc::clone(&context);
    daemon::serve_vsock(
        wt_control_protocol::CONTROL_VSOCK_PORT,
        move |cid| {
            control_resolver
                .world_id_for_vsock_cid(cid)
                .map_err(anyhow::Error::msg)
        },
        move |owner, request, progress| {
            handle_daemon_request(&world_context, owner, request, progress)
        },
    )?;
    daemon::serve(Path::new(CONTROL_SOCKET_PATH), move |request, progress| {
        handle_daemon_request(&context, &owner, request, progress)
    })
}

fn create_world_keys_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error).with_context(|| format!("create {}", path.display())),
    }
}

fn open_gateway() -> Result<wt_observation::Gateway> {
    Ok(wt_observation::Gateway::open())
}

struct DaemonContext {
    state: StateConfig,
    operations: Operations,
    worker: wt_guest::host::Worker<LibvirtProvider>,
    gateway: wt_observation::Gateway,
    capacity_limit: wt_workload_registry::Resources,
    test_server: bool,
}

fn handle_daemon_request(
    context: &DaemonContext,
    owner: &str,
    request: ApiRequest,
    progress: &mut dyn std::io::Write,
) -> ApiResponse {
    let result = (|| {
        let store =
            Store::open(&context.state.database_path()).context("open instance registry")?;
        let service = Service::with_capacity_limit(
            store,
            context.worker.clone(),
            context.gateway.clone(),
            context.operations.clone(),
            context.capacity_limit,
        )
        .with_world_keys_dir(context.state.world_keys_dir());
        Ok::<_, anyhow::Error>(wt_server::handle_request_with_progress(
            &service,
            owner,
            request,
            context.test_server,
            progress,
        ))
    })();
    result.unwrap_or_else(request_initialization_error)
}

fn request_initialization_error(error: anyhow::Error) -> ApiResponse {
    eprintln!("wt-server: initialize request: {error:#}");
    ApiResponse::error(ApiError::new(
        ErrorCode::Internal,
        format!("initialize request: {error:#}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_clients_are_rejected_only_by_test_servers() {
        assert!(reject_remote_test_server(false, false).is_ok());
        assert!(reject_remote_test_server(false, true).is_ok());
        assert!(reject_remote_test_server(true, false).is_ok());
        insta::assert_snapshot!(
            reject_remote_test_server(true, true).unwrap_err().to_string(),
            @"WT test server refuses remote OpenSSH clients"
        );
    }

    #[test]
    fn request_initialization_errors_remain_internal_responses() {
        let response = request_initialization_error(anyhow::anyhow!("database is locked"));
        let wt_control_protocol::Outcome::Error { error } = response.outcome else {
            panic!("initialization failure must return an error response");
        };

        assert_eq!(error.code, ErrorCode::Internal);
        insta::assert_snapshot!(error.message, @"initialize request: database is locked");
    }
}
