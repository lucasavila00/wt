use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wt_client::config::ClientConfig;
use wt_client::inventory::ContextWorld;
use wt_control_protocol::WorldId;

const REFRESH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ActionLog {
    Loading,
    Loaded(Vec<String>),
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorldActionLog {
    pub(super) context: String,
    pub(super) world_id: WorldId,
    pub(super) actions: Option<Vec<String>>,
}

pub(super) struct Refresh {
    pub(super) updates: Receiver<WorldActionLog>,
    cancelled: Arc<AtomicBool>,
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

enum Command {
    Reconcile(Vec<ContextWorld>),
    Stop,
}

impl Refresh {
    pub(super) fn start(_config: ClientConfig, worlds: Vec<ContextWorld>) -> Self {
        let (updates_tx, updates) = mpsc::channel();
        let (commands, command_rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker = thread::Builder::new()
            .name("wt-shell-action-log-refresh".into())
            .spawn(move || {
                let mut worlds = worlds;
                loop {
                    for world in &worlds {
                        if worker_cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        if updates_tx
                            .send(WorldActionLog {
                                context: world.context.clone(),
                                world_id: world.world.world_id,
                                actions: Some(Vec::new()),
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    if !wait_for_next_refresh(&command_rx, &mut worlds, REFRESH_INTERVAL) {
                        return;
                    }
                }
            })
            .expect("start wt shell action log refresh worker");
        Self {
            updates,
            cancelled,
            commands,
            worker: Some(worker),
        }
    }

    pub(super) fn reconcile(&self, worlds: Vec<ContextWorld>) {
        let _ = self.commands.send(Command::Reconcile(worlds));
    }
}

fn wait_for_next_refresh(
    commands: &Receiver<Command>,
    worlds: &mut Vec<ContextWorld>,
    interval: Duration,
) -> bool {
    let deadline = Instant::now() + interval;
    loop {
        match commands.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Command::Reconcile(updated)) => {
                *worlds = updated;
                for command in commands.try_iter() {
                    match command {
                        Command::Reconcile(updated) => *worlds = updated,
                        Command::Stop => return false,
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => return true,
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.commands.send(Command::Stop);
        self.worker.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_reconciliation_does_not_reset_the_refresh_interval() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Command::Reconcile(Vec::new())).unwrap();
        let started = Instant::now();

        assert!(wait_for_next_refresh(
            &receiver,
            &mut Vec::new(),
            Duration::from_millis(25)
        ));
        assert!(started.elapsed() >= Duration::from_millis(20));
    }
}
