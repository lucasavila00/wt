use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Condvar, Mutex,
};
use tempfile::TempDir;
use wt_control_protocol::{CreateWorld, WorldId, WorldName};
use wt_guest::{GuestAccess, WorldInspection, WorldProvisionSpec, WorldWorker};
use wt_libvirt_kvm::WorkerError;
use wt_server::operations::Operations;
use wt_server::service::{PaneObservationStore, Service};
use wt_workload_registry::Store;

/// A world's own public key and the key of the world that created it.
pub(crate) type ProvisionedKeys = (String, Option<String>);

#[derive(Clone, Default)]
pub(crate) struct Worker {
    pub(crate) provisions: Arc<AtomicUsize>,
    pub(crate) destroys: Arc<AtomicUsize>,
    pub(crate) inspections: Arc<AtomicUsize>,
    pub(crate) starts: Arc<AtomicUsize>,
    pub(crate) stops: Arc<AtomicUsize>,
    pub(crate) destroyed_disks: Arc<Mutex<Vec<WorldId>>>,
    pub(crate) provisioned_disks: Arc<Mutex<Vec<WorldId>>>,
    pub(crate) provisioned_keys: Arc<Mutex<Vec<ProvisionedKeys>>>,
    pub(crate) provision_gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    pub(crate) missing: bool,
    pub(crate) changed_guest_identity: bool,
    pub(crate) provision_error: bool,
    pub(crate) stopped: bool,
    pub(crate) is_stopped: Arc<AtomicBool>,
    pub(crate) stop_error: bool,
    pub(crate) disk_usage_bytes: u64,
    /// Smallest disk `validate_disk` accepts, like the guest image size.
    pub(crate) minimum_disk_gib: u64,
    /// Worlds whose provisioning failed before their disk was created.
    pub(crate) diskless: Arc<Mutex<Vec<WorldId>>>,
}

#[derive(Clone, Default)]
pub(crate) struct Gateway {
    pub(crate) deactivated_worlds: Arc<Mutex<Vec<WorldId>>>,
}

impl PaneObservationStore for Gateway {
    fn pane_observations(
        &self,
        _world_id: WorldId,
    ) -> Result<Vec<wt_observation::PaneObservationSnapshot>, String> {
        Ok(Vec::new())
    }

    fn activate_world(&self, _world_id: WorldId) -> Result<(), String> {
        Ok(())
    }

    fn deactivate_world(&self, world_id: WorldId) -> Result<(), String> {
        self.deactivated_worlds.lock().unwrap().push(world_id);
        Ok(())
    }
}

impl WorldWorker for Worker {
    fn provision(
        &self,
        spec: WorldProvisionSpec<'_>,
        _log: &mut dyn std::io::Write,
    ) -> Result<GuestAccess, WorkerError> {
        self.provisions.fetch_add(1, Ordering::SeqCst);
        self.provisioned_disks.lock().unwrap().push(spec.world_id);
        self.provisioned_keys.lock().unwrap().push((
            spec.world_key.public_key.clone(),
            spec.parent_public_key.map(str::to_owned),
        ));
        if let Some(gate) = &self.provision_gate {
            let (ready, wake) = &**gate;
            let mut released = ready.lock().unwrap();
            while !*released {
                released = wake.wait(released).unwrap();
            }
        }
        if self.provision_error {
            self.diskless.lock().unwrap().push(spec.world_id);
            return Err(WorkerError::new("provision failed"));
        }
        Ok(world())
    }

    fn destroy(&self, world_id: WorldId) -> Result<(), WorkerError> {
        self.destroys.fetch_add(1, Ordering::SeqCst);
        self.destroyed_disks.lock().unwrap().push(world_id);
        Ok(())
    }

    fn inspect(&self, _world_id: WorldId) -> Result<WorldInspection, WorkerError> {
        self.inspections.fetch_add(1, Ordering::SeqCst);
        if self.missing {
            return Ok(WorldInspection::Missing);
        }
        if self.stopped || self.is_stopped.load(Ordering::SeqCst) {
            return Ok(WorldInspection::Stopped {
                reason: Some("crashed".into()),
            });
        }
        let mut inspected = world();
        if self.changed_guest_identity {
            inspected = GuestAccess::from_guest_ip(
                "192.0.2.2",
                vec!["ssh-ed25519 AAAACHANGED guest".into()],
            );
        }
        Ok(WorldInspection::Running(inspected))
    }

    fn start(&self, _world_id: WorldId) -> Result<GuestAccess, WorkerError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.is_stopped.store(false, Ordering::SeqCst);
        Ok(world())
    }

    fn stop(&self, _world_id: WorldId) -> Result<(), WorkerError> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        if self.stop_error {
            Err(WorkerError::new("shutdown timed out"))
        } else {
            self.is_stopped.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn disk_usage(&self, world_id: WorldId) -> Result<Option<u64>, WorkerError> {
        if self.diskless.lock().unwrap().contains(&world_id) {
            return Ok(None);
        }
        Ok(Some(self.disk_usage_bytes))
    }

    fn validate_disk(&self, disk_gib: u64) -> Result<(), WorkerError> {
        if disk_gib < self.minimum_disk_gib {
            return Err(WorkerError::new(format!(
                "machine disk is {disk_gib} GiB but the guest image requires at least {} GiB",
                self.minimum_disk_gib
            )));
        }
        Ok(())
    }
}

fn world() -> GuestAccess {
    GuestAccess::from_guest_ip("192.0.2.2", vec!["ssh-ed25519 AAAATEST guest".into()])
}

pub(crate) fn create(name: &str) -> CreateWorld {
    CreateWorld {
        name: WorldName::parse(name).unwrap(),
        vcpus: 1,
        memory_mib: 1024,
        disk_gib: 8,
        git_user_name: "Test User".into(),
        git_user_email: "test@example.invalid".into(),
    }
}

pub(crate) fn service(temp: &TempDir, worker: Worker) -> Service<Worker, Gateway> {
    Service::new(
        Store::open(&temp.path().join("worlds.db")).unwrap(),
        worker,
        Gateway::default(),
        Operations::default(),
        64 * 1024,
    )
}
