use super::*;
use std::time::{Duration, Instant};
use wt_libvirt_kvm::{
    GuestTransport, LibvirtProvider, MachineInspection, MachineProvider, MachineSpec, RunRequest,
};
use wt_world::WorldId;

pub(super) fn verify_publication(
    input: &InstallInput,
    server: &ServerConfig,
    image: &Path,
) -> Result<()> {
    println!("Probing guest SSH authorized-keys share through virtiofs...");
    wt_server::validate_process_identity().map_err(anyhow::Error::msg)?;
    wt_server::validate_shared_roots().map_err(anyhow::Error::msg)?;
    let world_id = WorldId::from(uuid::Uuid::nil());
    let identity = wt_server::server_identity().map_err(anyhow::Error::msg)?;
    let mut machine_config = server.machine_config(identity);
    machine_config.image = image.to_path_buf();
    let provider = LibvirtProvider::new(machine_config).map_err(anyhow::Error::msg)?;
    match provider.inspect(world_id) {
        Ok(MachineInspection::Missing) => {}
        Ok(other) => bail!("stale shared identity probe machine exists: {other:?}"),
        Err(error) => bail!("inspect shared identity probe machine: {error}"),
    }
    let spec = MachineSpec {
        world_id,
        memory_mib: input.image.build_memory_mib,
        vcpus: input.image.build_vcpus,
        disk_gib: input.image.build_disk_gib,
    };
    let result = (|| {
        let machine = provider
            .create(&spec, &mut std::io::sink())
            .map_err(anyhow::Error::msg)?;
        let deadline = Instant::now() + Duration::from_secs(server.guest.boot_timeout_seconds);
        run_guest(
            machine.transport.as_ref(),
            wt_guest::MOUNT_SHARED_FILES_HELPER,
            &[],
            deadline,
            "mount shared files for SSH authorized-keys probe",
        )?;
        run_guest(
            machine.transport.as_ref(),
            "/bin/sh",
            &[
                "-c",
                "set -euC; test \"$(findmnt --noheadings --output SOURCE,FSTYPE --mountpoint /run/wt-ssh-authorized-keys | awk 'NR == 1 { print $1 \" \" $2 }')\" = 'wt-ssh-authorized-keys virtiofs'; test -f /run/wt-ssh-authorized-keys/authorized_keys; test -s /run/wt-ssh-authorized-keys/authorized_keys",
            ],
            deadline,
            "verify SSH authorized-keys virtiofs share",
        )?;
        Ok(())
    })();
    let cleanup = provider
        .delete(world_id)
        .map_err(|error| anyhow::anyhow!(error.to_string()));
    match (result, cleanup) {
        (Ok(()), Ok(())) => {
            println!("Validated host/guest SSH authorized-keys virtiofs share.");
            Ok(())
        }
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(cleanup)) => Err(cleanup.context("clean up shared identity probe machine")),
        (Err(error), Err(cleanup)) => Err(error.context(format!(
            "shared identity probe cleanup also failed: {cleanup:#}"
        ))),
    }
}

fn run_guest(
    transport: &dyn GuestTransport,
    executable: &str,
    args: &[&str],
    deadline: Instant,
    action: &str,
) -> Result<()> {
    let output = transport
        .run(
            &RunRequest {
                executable,
                args,
                stdin: None,
                deadline,
            },
            &mut std::io::sink(),
        )
        .map_err(anyhow::Error::msg)?;
    if output.exit_code != 0 {
        bail!(
            "{action}: exit code {}: {}",
            output.exit_code,
            String::from_utf8_lossy(&output.diagnostic_tail).trim()
        );
    }
    Ok(())
}
