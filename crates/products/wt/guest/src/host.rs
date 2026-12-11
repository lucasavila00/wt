use crate::{GuestAccess, HostConfig};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use wt_control_protocol::SshAccess;
use wt_libvirt_kvm::{
    GuestTransport, Machine, MachineInspection, MachineProvider, MachineSpec, RunRequest,
    WorkerError,
};
use wt_world::WorldId;

const PREPARE: &str = "/usr/local/libexec/wt-guest-prepare";
/// The world's own SSH identity, used by the `wt` client inside it to reach
/// the worlds it creates.
pub const WORLD_KEY_PATH: &str = "/home/wt/.ssh/wt_world_ed25519";

pub struct WorldProvisionSpec<'a> {
    pub world_id: WorldId,
    pub memory_mib: u64,
    pub vcpus: u32,
    pub disk_gib: u64,
    pub git_user_name: &'a str,
    pub git_user_email: &'a str,
    pub world_key: &'a WorldKey,
    /// Public key of the world that requested this one; its `wt` client may
    /// log in. `None` for worlds the host created.
    pub parent_public_key: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub enum WorldInspection {
    Missing,
    Running(GuestAccess),
    Stopped { reason: Option<String> },
}

#[derive(Clone)]
pub struct Worker<P> {
    provider: P,
    readiness_timeout: Duration,
    config: HostConfig,
}

impl<P> Worker<P> {
    pub fn new(
        provider: P,
        readiness_timeout: Duration,
        config: HostConfig,
    ) -> Result<Self, WorkerError> {
        config.validate()?;
        Ok(Self {
            provider,
            readiness_timeout,
            config,
        })
    }
}

impl<P: MachineProvider> crate::WorldWorker for Worker<P> {
    fn provision(
        &self,
        spec: WorldProvisionSpec<'_>,
        log: &mut dyn Write,
    ) -> Result<GuestAccess, WorkerError> {
        crate::verify_pinned_image_identity(self.provider.image_path(), self.config.identity)?;
        let creation_started = Instant::now();
        let phase_started = Instant::now();
        let readiness_key = ReadinessKey::generate()?;
        crate::write_creation_timing(log, "generate readiness key", phase_started.elapsed())?;
        let mut authorized_keys = vec![readiness_key.public_key.clone()];
        authorized_keys.extend(spec.parent_public_key.map(str::to_owned));
        let phase_started = Instant::now();
        let machine = self.provider.create(
            &MachineSpec {
                world_id: spec.world_id,
                memory_mib: spec.memory_mib,
                vcpus: spec.vcpus,
                disk_gib: spec.disk_gib,
            },
            log,
        )?;
        crate::write_creation_timing(log, "create and boot machine", phase_started.elapsed())?;
        let deadline = Instant::now() + self.readiness_timeout;
        let phase_started = Instant::now();
        run_prepare(machine.transport.as_ref(), "wait", None, deadline, log)?;
        crate::write_creation_timing(log, "wait for guest system", phase_started.elapsed())?;
        let phase_started = Instant::now();
        run_prepare(
            machine.transport.as_ref(),
            "access-policy",
            None,
            deadline,
            log,
        )?;
        crate::write_creation_timing(log, "apply guest access policy", phase_started.elapsed())?;
        let phase_started = Instant::now();
        self.config.provision(
            machine.transport.as_ref(),
            crate::guest::ProvisionSpec {
                authorized_keys: &authorized_keys,
                git_user_name: spec.git_user_name,
                git_user_email: spec.git_user_email,
            },
            deadline,
            log,
        )?;
        crate::write_creation_timing(log, "configure guest", phase_started.elapsed())?;
        let phase_started = Instant::now();
        install_world_key(machine.transport.as_ref(), spec.world_key, deadline)?;
        crate::write_creation_timing(log, "install world SSH key", phase_started.elapsed())?;
        let phase_started = Instant::now();
        let access = inspect_machine(&machine, self.readiness_timeout, log)?;
        crate::write_creation_timing(log, "inspect guest SSH", phase_started.elapsed())?;
        let phase_started = Instant::now();
        verify_login(
            access.ssh(),
            readiness_key.private_key(),
            readiness_key.path(),
        )?;
        crate::write_creation_timing(log, "verify guest SSH login", phase_started.elapsed())?;
        let phase_started = Instant::now();
        run_prepare(
            machine.transport.as_ref(),
            "remove-key",
            Some(readiness_key.public_key.as_bytes()),
            Instant::now() + self.readiness_timeout,
            log,
        )?;
        crate::write_creation_timing(log, "remove readiness key", phase_started.elapsed())?;
        crate::write_creation_timing(log, "total server provisioning", creation_started.elapsed())?;
        Ok(access)
    }

    fn destroy(&self, world_id: WorldId) -> Result<(), WorkerError> {
        self.provider.delete(world_id)
    }

    fn inspect(&self, world_id: WorldId) -> Result<WorldInspection, WorkerError> {
        match self.provider.inspect(world_id)? {
            MachineInspection::Missing => Ok(WorldInspection::Missing),
            MachineInspection::Stopped { reason } => Ok(WorldInspection::Stopped { reason }),
            MachineInspection::Running(machine) => {
                inspect_machine(&machine, self.readiness_timeout, &mut std::io::sink())
                    .map(WorldInspection::Running)
            }
        }
    }

    fn start(&self, world_id: WorldId) -> Result<GuestAccess, WorkerError> {
        let machine = self.provider.start(world_id)?;
        run_prepare(
            machine.transport.as_ref(),
            "wait",
            None,
            Instant::now() + self.readiness_timeout,
            &mut std::io::sink(),
        )?;
        self.config.mount_shared_files(
            machine.transport.as_ref(),
            Instant::now() + self.readiness_timeout,
            &mut std::io::sink(),
        )?;
        inspect_machine(&machine, self.readiness_timeout, &mut std::io::sink())
    }

    fn stop(&self, world_id: WorldId) -> Result<(), WorkerError> {
        self.provider.stop(world_id)
    }

    fn disk_usage(&self, world_id: WorldId) -> Result<Option<u64>, WorkerError> {
        self.provider.disk_usage(world_id)
    }

    fn validate_disk(&self, disk_gib: u64) -> Result<(), WorkerError> {
        self.provider.validate_disk(disk_gib)
    }
}

/// An ed25519 key pair generated on the host for one world.
pub struct WorldKey {
    private_key: Vec<u8>,
    pub public_key: String,
}

impl WorldKey {
    pub fn generate() -> Result<Self, WorkerError> {
        let key = ReadinessKey::generate()?;
        let private_key = fs::read(key.private_key())
            .map_err(|error| WorkerError::new(format!("read world SSH key: {error}")))?;
        Ok(Self {
            private_key,
            public_key: key.public_key,
        })
    }
}

fn install_world_key(
    transport: &dyn GuestTransport,
    key: &WorldKey,
    deadline: Instant,
) -> Result<(), WorkerError> {
    let public_key = format!("{}\n", key.public_key);
    let public_path = format!("{WORLD_KEY_PATH}.pub");
    for (path, contents, mode) in [
        (WORLD_KEY_PATH, key.private_key.as_slice(), 0o600),
        (public_path.as_str(), public_key.as_bytes(), 0o644),
    ] {
        transport
            .write_file(&wt_libvirt_kvm::WriteFileRequest {
                path,
                contents,
                owner: crate::GUEST_USER,
                group: crate::GUEST_GROUP,
                mode,
                deadline,
            })
            .map_err(WorkerError::from)?;
    }
    Ok(())
}

struct ReadinessKey {
    directory: tempfile::TempDir,
    public_key: String,
}

impl ReadinessKey {
    fn generate() -> Result<Self, WorkerError> {
        let directory = tempfile::tempdir().map_err(|error| {
            WorkerError::new(format!("create SSH readiness directory: {error}"))
        })?;
        let private_key = directory.path().join("key");
        let output = Command::new("/usr/bin/ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&private_key)
            .output()
            .map_err(|error| WorkerError::new(format!("generate SSH readiness key: {error}")))?;
        if !output.status.success() {
            return Err(WorkerError::new(format!(
                "generate SSH readiness key: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let public_key = fs::read_to_string(private_key.with_extension("pub"))
            .map_err(|error| WorkerError::new(format!("read SSH readiness key: {error}")))?
            .trim()
            .to_owned();
        let mut public_key = ssh_key::PublicKey::from_openssh(&public_key)
            .map_err(|error| WorkerError::new(format!("parse SSH readiness key: {error}")))?;
        public_key.set_comment("");
        let public_key = public_key
            .to_openssh()
            .map_err(|error| WorkerError::new(format!("encode SSH readiness key: {error}")))?;
        Ok(Self {
            directory,
            public_key,
        })
    }

    fn private_key(&self) -> PathBuf {
        self.directory.path().join("key")
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }
}

fn inspect_machine(
    machine: &Machine,
    timeout: Duration,
    _log: &mut dyn Write,
) -> Result<GuestAccess, WorkerError> {
    let deadline = Instant::now() + timeout;
    let host_keys = crate::read_host_keys(machine.transport.as_ref(), deadline)?;
    crate::verify_guest_ssh(&machine.guest_ip, &host_keys, deadline)?;
    Ok(GuestAccess::from_guest_ip(
        machine.guest_ip.clone(),
        host_keys,
    ))
}

fn run_prepare(
    transport: &dyn GuestTransport,
    action: &str,
    stdin: Option<&[u8]>,
    deadline: Instant,
    log: &mut dyn Write,
) -> Result<(), WorkerError> {
    let output = transport.run(
        &RunRequest {
            executable: PREPARE,
            args: &[action],
            stdin,
            deadline,
        },
        log,
    )?;
    if output.exit_code != 0 {
        return Err(WorkerError::new(format!(
            "prepare host {action}: exit code {}: {}",
            output.exit_code,
            String::from_utf8_lossy(&output.diagnostic_tail).trim()
        )));
    }
    Ok(())
}

fn verify_login(
    ssh: &SshAccess,
    private_key: PathBuf,
    directory: &Path,
) -> Result<(), WorkerError> {
    let known_hosts = directory.join("known_hosts");
    let contents = crate::normalized_host_keys(&ssh.host_keys.join("\n"))
        .into_iter()
        .map(|key| format!("{} {key}\n", ssh.host))
        .collect::<String>();
    if contents.is_empty() {
        return Err(WorkerError::new("SSH login readiness: no valid host keys"));
    }
    fs::write(&known_hosts, contents)
        .map_err(|error| WorkerError::new(format!("write SSH readiness known hosts: {error}")))?;
    let output = Command::new("/usr/bin/ssh")
        .args([
            "-F",
            "/dev/null",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "StrictHostKeyChecking=yes",
        ])
        .arg("-o")
        .arg(format!("UserKnownHostsFile={}", known_hosts.display()))
        .args(["-i"])
        .arg(private_key)
        .args([
            "-p",
            &ssh.port.to_string(),
            &format!("{}@{}", ssh.user, ssh.host),
            "true",
        ])
        .output()
        .map_err(|error| WorkerError::new(format!("verify SSH login readiness: {error}")))?;
    if !output.status.success() {
        return Err(WorkerError::new(format!(
            "SSH login readiness failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorldWorker;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Clone)]
    struct FakeProvider {
        image: PathBuf,
        create_calls: Arc<AtomicUsize>,
    }

    impl MachineProvider for FakeProvider {
        fn image_path(&self) -> &Path {
            &self.image
        }

        fn create(
            &self,
            _spec: &MachineSpec,
            _progress: &mut dyn Write,
        ) -> Result<Machine, WorkerError> {
            self.create_calls.fetch_add(1, Ordering::SeqCst);
            Err(WorkerError::new("unexpected machine creation"))
        }

        fn inspect(&self, _world_id: WorldId) -> Result<MachineInspection, WorkerError> {
            unreachable!()
        }

        fn start(&self, _world_id: WorldId) -> Result<Machine, WorkerError> {
            unreachable!()
        }

        fn stop(&self, _world_id: WorldId) -> Result<(), WorkerError> {
            unreachable!()
        }

        fn disk_usage(&self, _world_id: WorldId) -> Result<Option<u64>, WorkerError> {
            unreachable!()
        }

        fn validate_disk(&self, _disk_gib: u64) -> Result<(), WorkerError> {
            unreachable!()
        }

        fn delete(&self, _world_id: WorldId) -> Result<(), WorkerError> {
            unreachable!()
        }
    }

    #[test]
    fn identity_mismatch_fails_before_machine_creation() {
        let directory = tempfile::tempdir().unwrap();
        let image = directory.path().join("host.qcow2");
        fs::write(
            crate::guest::image_manifest_path(&image),
            r#"{"guest_identity":{"uid":1000,"gid":1000}}"#,
        )
        .unwrap();
        let create_calls = Arc::new(AtomicUsize::new(0));
        let worker = Worker::new(
            FakeProvider {
                image,
                create_calls: Arc::clone(&create_calls),
            },
            Duration::from_secs(1),
            HostConfig {
                observation: crate::ObservationConfig { vsock_port: 18017 },
                identity: crate::GuestIdentity { uid: 990, gid: 990 },
            },
        )
        .unwrap();
        let error = worker
            .provision(
                WorldProvisionSpec {
                    world_id: WorldId::from(uuid::Uuid::nil()),
                    memory_mib: 1024,
                    vcpus: 1,
                    disk_gib: 16,
                    git_user_name: "WT",
                    git_user_email: "wt@example.com",
                    world_key: &WorldKey {
                        private_key: Vec::new(),
                        public_key: String::new(),
                    },
                    parent_public_key: None,
                },
                &mut std::io::sink(),
            )
            .unwrap_err();

        assert_eq!(create_calls.load(Ordering::SeqCst), 0);
        insta::assert_snapshot!(error.to_string(), @"guest image guest identity mismatch: expected UID/GID 990:990, got 1000:1000");
    }
}
