use super::{pane, CONTEXT_REQUEST_TIMEOUT, REFRESH_INTERVAL};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use wt_client::config::ClientConfig;
use wt_client::inventory;

pub(super) struct WorldRefresh {
    pub(super) updates: Receiver<WorldSnapshot>,
    pub(super) generation: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
    stop: Sender<()>,
    worker: Option<JoinHandle<()>>,
}

pub(super) struct WorldSnapshot {
    pub(super) generation: u64,
    pub(super) worlds: Vec<inventory::ContextWorld>,
    pub(super) capacity: wt_control_protocol::ResourceCapacity,
    pub(super) capacities:
        std::collections::BTreeMap<String, wt_control_protocol::ResourceCapacity>,
    pub(super) failures: Vec<String>,
    pub(super) ssh_sync_error: Option<String>,
    /// Qualified names of worlds whose SSH access is not in the last
    /// successful inventory sync. They are listed but cannot be opened.
    pub(super) blocked_worlds: Vec<String>,
}

/// (qualified name, host, port, host keys) for each world with SSH access,
/// sorted by name. Compared against the last successful sync to decide
/// whether the managed inventory needs updating.
type SshAccessList = Vec<(String, String, u16, Vec<String>)>;

fn ssh_access(worlds: &[inventory::ContextWorld]) -> SshAccessList {
    let mut access: SshAccessList = worlds
        .iter()
        .filter(|item| wt_client::ssh::has_alias(item))
        .map(|item| {
            let ssh = item.world.ssh.as_ref().expect("filtered SSH access");
            (
                item.qualified_name(),
                ssh.host.clone(),
                ssh.port,
                ssh.host_keys.clone(),
            )
        })
        .collect();
    access.sort();
    access
}

/// Worlds in `access` that the last successful sync did not contain.
fn changed_worlds(access: &SshAccessList, synced: &SshAccessList) -> Vec<String> {
    access
        .iter()
        .filter(|entry| !synced.contains(entry))
        .map(|entry| entry.0.clone())
        .collect()
}

pub(super) struct PaneRefresh {
    pub(super) updates: Receiver<Vec<pane::PaneContextSnapshot>>,
    cancelled: Arc<AtomicBool>,
    commands: Sender<PaneRefreshCommand>,
    worker: Option<JoinHandle<()>>,
}

enum PaneRefreshCommand {
    Stop,
}

pub(super) fn updated_at() -> String {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("zero is a valid nanosecond")
        .format(&Rfc3339)
        .expect("UTC timestamps support RFC 3339")
}

impl WorldRefresh {
    pub(super) fn start(config: ClientConfig) -> Self {
        let (updates_tx, updates) = mpsc::sync_channel(1);
        let (stop, stop_rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_generation = Arc::clone(&generation);
        let worker_cancelled = Arc::clone(&cancelled);
        let mut synced: SshAccessList = Vec::new();
        let worker = thread::Builder::new()
            .name("wt-shell-world-refresh".into())
            .spawn(move || loop {
                if stop_rx.recv_timeout(REFRESH_INTERVAL).is_ok() {
                    break;
                }
                let generation = worker_generation.load(Ordering::Relaxed);
                let report = inventory::list_all_with_timeout(
                    &config,
                    CONTEXT_REQUEST_TIMEOUT,
                    &worker_cancelled,
                );
                if worker_cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let failures: Vec<String> = report
                    .failures
                    .into_iter()
                    .map(|failure| {
                        failure
                            .to_string()
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .collect();
                let access = ssh_access(&report.worlds);
                let mut ssh_sync_error = None;
                let mut blocked_worlds = Vec::new();
                if failures.is_empty() && access != synced {
                    match wt_client::ssh::sync(&config, &report.worlds) {
                        Ok(_) => synced = access,
                        Err(error) => {
                            ssh_sync_error =
                                Some(format!("SSH inventory synchronization failed: {error:#}"));
                            blocked_worlds = changed_worlds(&access, &synced);
                        }
                    }
                }
                match updates_tx.try_send(WorldSnapshot {
                    generation,
                    worlds: report.worlds,
                    capacity: report.capacity,
                    capacities: report.capacity_by_context,
                    failures,
                    ssh_sync_error,
                    blocked_worlds,
                }) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => break,
                }
            })
            .expect("start wt shell world refresh worker");
        Self {
            updates,
            generation,
            cancelled,
            stop,
            worker: Some(worker),
        }
    }

    pub(super) fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for WorldRefresh {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.stop.send(());
        self.worker.take();
    }
}

impl PaneRefresh {
    pub(super) fn start(config: ClientConfig) -> Self {
        let (updates_tx, updates) = mpsc::sync_channel(1);
        let (commands, command_rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker = thread::Builder::new()
            .name("wt-shell-pane-refresh".into())
            .spawn(move || loop {
                let snapshot = pane::load_snapshots(&config, &worker_cancelled);
                if worker_cancelled.load(Ordering::Relaxed) {
                    break;
                }
                match updates_tx.try_send(snapshot) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => break,
                }
                match command_rx.recv_timeout(REFRESH_INTERVAL) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Ok(PaneRefreshCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break
                    }
                }
            })
            .expect("start wt shell pane refresh worker");
        Self {
            updates,
            cancelled,
            commands,
            worker: Some(worker),
        }
    }
}

impl Drop for PaneRefresh {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.commands.send(PaneRefreshCommand::Stop);
        self.worker.take();
    }
}

pub(super) fn take_current_snapshot(
    updates: &Receiver<WorldSnapshot>,
    generation: u64,
) -> Option<WorldSnapshot> {
    updates
        .try_iter()
        .last()
        .filter(|snapshot| snapshot.generation == generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use uuid::Uuid;
    use wt_control_protocol::{SshAccess, World, WorldName, WorldStatus};

    fn world(name: &str, host: &str, port: u16, host_key: &str) -> inventory::ContextWorld {
        inventory::ContextWorld {
            context: "local".into(),
            disk_usage_bytes: None,
            created_by: None,
            world: World {
                world_id: Uuid::new_v4().into(),
                name: WorldName::parse(name).unwrap(),
                owner: "lucas".into(),
                status: WorldStatus::Running,
                vcpus: 2,
                memory_mib: 4096,
                disk_gib: 32,
                guest_ip: Some(host.into()),
                last_error: None,
                ssh: Some(SshAccess {
                    user: "wt".into(),
                    host: host.into(),
                    port,
                    host_keys: vec![format!("ssh-ed25519 {host_key} guest")],
                }),
            },
        }
    }

    #[test]
    fn unchanged_access_needs_no_sync_and_changed_worlds_are_blocked() {
        let alpha = world("alpha", "192.0.2.2", 22, "KEYA");
        let beta = world("beta", "192.0.2.3", 22, "KEYB");
        let synced = ssh_access(&[alpha.clone(), beta.clone()]);

        assert_eq!(ssh_access(&[beta, alpha.clone()]), synced);
        assert_ne!(ssh_access(&[]), synced);

        let moved = world("alpha", "192.0.2.9", 22, "KEYA");
        assert_eq!(
            changed_worlds(&ssh_access(&[moved]), &synced),
            ["local.alpha"]
        );
        let reported = world("alpha", "192.0.2.2", 2222, "KEYA");
        assert_eq!(
            changed_worlds(&ssh_access(&[reported]), &synced),
            ["local.alpha"]
        );
        let rekeyed = world("alpha", "192.0.2.2", 22, "OTHER");
        assert_eq!(
            changed_worlds(&ssh_access(&[rekeyed]), &synced),
            ["local.alpha"]
        );
        let gamma = world("gamma", "192.0.2.4", 22, "KEYC");
        assert_eq!(
            changed_worlds(&ssh_access(&[alpha, gamma]), &synced),
            ["local.gamma"]
        );
    }

    #[test]
    fn dropping_a_refresh_worker_does_not_wait_for_it() {
        let (_updates_sender, updates) = mpsc::sync_channel(1);
        let (stop, _stop_receiver) = mpsc::channel();
        let worker = thread::spawn(|| thread::sleep(Duration::from_millis(250)));
        let refresh = WorldRefresh {
            updates,
            generation: Arc::new(AtomicU64::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
            stop,
            worker: Some(worker),
        };

        let started = Instant::now();
        drop(refresh);

        assert!(started.elapsed() < Duration::from_millis(100));
    }
}
