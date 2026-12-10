use crate::{
    ClientOperation, ControlRequest, ControlResponse, DuplexStream, TransportRequest,
    TransportResponse, PROTOCOL_VERSION,
};
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use uuid::Uuid;
use wt_world::WorldId;

#[derive(Clone)]
pub struct Gateway {
    world_state: Arc<Mutex<WorldState>>,
}

#[derive(Default)]
struct WorldState {
    snapshots: std::collections::BTreeMap<WorldId, Vec<PaneObservationSnapshot>>,
    inactive_worlds: std::collections::BTreeSet<WorldId>,
    generations: std::collections::BTreeMap<WorldId, u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaneObservationSnapshot {
    pub tmux_session: String,
    pub pane_id: String,
    screen_fingerprint: String,
    pub cwd: String,
    pub git_branch: Option<String>,
    pub changed_at_unix_ms: i64,
    pub observed_at_unix_ms: i64,
    pub render: wt_control_protocol::PaneRender,
}

#[derive(Debug)]
struct AuthorizedWorld {
    world_id: WorldId,
    pane_generation: u64,
}

impl Gateway {
    pub fn open() -> Self {
        Self {
            world_state: Arc::new(Mutex::new(WorldState::default())),
        }
    }

    pub fn handle_control<S: Read + Write>(&self, mut stream: S) -> Result<()> {
        let request: ControlRequest = crate::read_json_line(&mut stream)?;
        let response = match self.control(request) {
            Ok(response) => response,
            Err(error) => ControlResponse::error(format!("{error:#}")),
        };
        crate::write_json_line(&mut stream, &response)
    }

    pub fn control(&self, request: ControlRequest) -> Result<ControlResponse> {
        match request {
            ControlRequest::ActivateWorld { world_id } => {
                self.activate_world(parse_world_id(&world_id)?)?;
                Ok(ControlResponse::ok())
            }
            ControlRequest::DeactivateWorld { world_id } => {
                self.deactivate_world(parse_world_id(&world_id)?)?;
                Ok(ControlResponse::ok())
            }
        }
    }

    pub fn handle_transport<S: DuplexStream>(
        &self,
        mut stream: S,
        world_id: WorldId,
    ) -> Result<()> {
        let request: TransportRequest = crate::read_json_line(&mut stream)?;
        let authorized = match self.authorize(&request, world_id) {
            Ok(authorized) => authorized,
            Err(error) => {
                crate::write_json_line(
                    &mut stream,
                    &TransportResponse::error(format!("{error:#}")),
                )?;
                return Ok(());
            }
        };
        match request.operation {
            ClientOperation::PaneObservations { panes } => {
                let response = match self.store_pane_observations(&panes, &authorized) {
                    Ok(()) => TransportResponse::ok(),
                    Err(error) => TransportResponse::error(format!("{error:#}")),
                };
                crate::write_json_line(&mut stream, &response)
            }
        }
    }

    fn store_pane_observations(
        &self,
        panes: &[crate::PaneObservation],
        authorized: &AuthorizedWorld,
    ) -> Result<()> {
        crate::protocol::validate_pane_observations(panes).map_err(anyhow::Error::msg)?;
        let observed_at_unix_ms = now_unix_ms()?;
        let mut observations = self
            .world_state
            .lock()
            .map_err(|_| anyhow::anyhow!("pane observation lock poisoned"))?;
        let world_id = authorized.world_id;
        if observations
            .generations
            .get(&world_id)
            .copied()
            .unwrap_or_default()
            != authorized.pane_generation
        {
            bail!("pane observation belongs to an expired world run");
        }
        if observations.inactive_worlds.contains(&world_id) {
            bail!("pane observations are inactive for this world");
        }
        replace_pane_observations(
            &mut observations.snapshots,
            world_id,
            panes,
            observed_at_unix_ms,
        );
        Ok(())
    }

    pub fn pane_observations(
        &self,
        world_id: WorldId,
    ) -> Result<Vec<crate::PaneObservationSnapshot>> {
        Ok(self
            .world_state
            .lock()
            .map_err(|_| anyhow::anyhow!("pane observation lock poisoned"))?
            .snapshots
            .get(&world_id)
            .cloned()
            .unwrap_or_default())
    }

    pub fn activate_world(&self, world_id: WorldId) -> Result<()> {
        let mut observations = self
            .world_state
            .lock()
            .map_err(|_| anyhow::anyhow!("pane observation lock poisoned"))?;
        if observations.inactive_worlds.remove(&world_id) {
            advance_pane_generation(&mut observations, world_id);
        }
        Ok(())
    }

    pub fn deactivate_world(&self, world_id: WorldId) -> Result<()> {
        let mut observations = self
            .world_state
            .lock()
            .map_err(|_| anyhow::anyhow!("pane observation lock poisoned"))?;
        if observations.inactive_worlds.insert(world_id) {
            advance_pane_generation(&mut observations, world_id);
        }
        observations.snapshots.remove(&world_id);
        Ok(())
    }

    fn authorize(&self, request: &TransportRequest, world_id: WorldId) -> Result<AuthorizedWorld> {
        if request.protocol_version != PROTOCOL_VERSION {
            bail!(
                "unsupported observation protocol version {}; expected {PROTOCOL_VERSION}",
                request.protocol_version
            );
        }
        let observations = self
            .world_state
            .lock()
            .map_err(|_| anyhow::anyhow!("pane observation lock poisoned"))?;
        if observations.inactive_worlds.contains(&world_id) {
            bail!("pane observations are inactive for this world");
        }
        let pane_generation =
            if matches!(&request.operation, ClientOperation::PaneObservations { .. }) {
                observations
                    .generations
                    .get(&world_id)
                    .copied()
                    .unwrap_or_default()
            } else {
                0
            };
        Ok(AuthorizedWorld {
            world_id,
            pane_generation,
        })
    }
}

fn replace_pane_observations(
    observations: &mut std::collections::BTreeMap<
        wt_world::WorldId,
        Vec<crate::PaneObservationSnapshot>,
    >,
    world_id: wt_world::WorldId,
    panes: &[crate::PaneObservation],
    observed_at_unix_ms: i64,
) {
    if panes.is_empty() {
        observations.remove(&world_id);
        return;
    }
    let existing = observations.get(&world_id);
    let replacements = panes
        .iter()
        .map(|pane| {
            let changed_at_unix_ms = existing
                .and_then(|existing| {
                    existing.iter().find(|snapshot| {
                        snapshot.tmux_session == pane.tmux_session
                            && snapshot.pane_id == pane.pane_id
                            && snapshot.screen_fingerprint == pane.screen_fingerprint
                    })
                })
                .map_or(observed_at_unix_ms, |snapshot| snapshot.changed_at_unix_ms);
            crate::PaneObservationSnapshot {
                tmux_session: pane.tmux_session.clone(),
                pane_id: pane.pane_id.clone(),
                screen_fingerprint: pane.screen_fingerprint.clone(),
                cwd: pane.cwd.clone(),
                git_branch: pane.git_branch.clone(),
                changed_at_unix_ms,
                observed_at_unix_ms,
                render: wt_control_protocol::PaneRender {
                    window_index: pane.window_index,
                    window_name: pane.window_name.clone(),
                    frame: pane.frame.clone(),
                },
            }
        })
        .collect();
    observations.insert(world_id, replacements);
}

fn advance_pane_generation(observations: &mut WorldState, world_id: WorldId) {
    let generation = observations.generations.entry(world_id).or_default();
    *generation = generation.wrapping_add(1);
}

fn now_unix_ms() -> Result<i64> {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system time is before Unix epoch")?
            .as_millis(),
    )
    .context("system time is too large")
}

fn parse_world_id(world_id: &str) -> Result<WorldId> {
    Ok(Uuid::parse_str(world_id)
        .context("invalid world ID")?
        .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wt_control_protocol::{PaneCell, PaneColor, PaneFrame};

    #[test]
    fn pane_observations_are_complete_transient_world_snapshots() {
        let frame = PaneFrame {
            rows: 1,
            columns: 1,
            cells: vec![PaneCell {
                text: "C".into(),
                foreground: PaneColor::Default,
                background: PaneColor::Default,
                bold: false,
                italic: false,
                underlined: false,
                inverse: false,
            }],
        };
        let panes = [crate::PaneObservation {
            tmux_session: "wt-host".into(),
            pane_id: "%1".into(),
            window_index: 0,
            window_name: "shell".into(),
            screen_fingerprint: "a".repeat(64),
            cwd: "/home/wt".into(),
            git_branch: None,
            frame: frame.clone(),
        }];
        let world_id = Uuid::nil().into();
        let mut observations = std::collections::BTreeMap::new();

        replace_pane_observations(&mut observations, world_id, &panes, 10);
        assert_eq!(observations[&world_id][0].render.frame, frame);
        assert_eq!(observations[&world_id][0].changed_at_unix_ms, 10);

        let mut renamed = panes[0].clone();
        renamed.window_index = 1;
        renamed.window_name = "make".into();
        renamed.cwd = "/home/wt/wt".into();
        replace_pane_observations(&mut observations, world_id, &[renamed.clone()], 20);
        assert_eq!(observations[&world_id][0].changed_at_unix_ms, 10);
        assert_eq!(observations[&world_id][0].observed_at_unix_ms, 20);
        assert_eq!(observations[&world_id][0].render.window_index, 1);
        assert_eq!(observations[&world_id][0].render.window_name, "make");
        assert_eq!(observations[&world_id][0].cwd, "/home/wt/wt");

        renamed.screen_fingerprint = "b".repeat(64);
        replace_pane_observations(&mut observations, world_id, &[renamed], 30);
        assert_eq!(observations[&world_id][0].changed_at_unix_ms, 30);

        replace_pane_observations(&mut observations, world_id, &[], 40);
        assert!(!observations.contains_key(&world_id));
    }

    #[test]
    fn world_run_epochs_reject_stale_and_inactive_pane_reports() {
        let gateway = Gateway::open();
        let world_uuid = Uuid::new_v4();
        let world_id = world_uuid.into();
        let request = TransportRequest {
            protocol_version: PROTOCOL_VERSION,
            operation: ClientOperation::PaneObservations { panes: Vec::new() },
        };
        let authorized = gateway.authorize(&request, world_id).unwrap();

        assert!(
            gateway
                .control(ControlRequest::DeactivateWorld {
                    world_id: world_uuid.to_string(),
                })
                .unwrap()
                .ok
        );
        assert!(gateway
            .store_pane_observations(&[], &authorized)
            .unwrap_err()
            .to_string()
            .contains("expired world run"));

        let inactive = gateway.authorize(&request, world_id).unwrap_err();
        assert!(inactive
            .to_string()
            .contains("pane observations are inactive for this world"));

        assert!(
            gateway
                .control(ControlRequest::ActivateWorld {
                    world_id: world_uuid.to_string(),
                })
                .unwrap()
                .ok
        );
        let authorized = gateway.authorize(&request, world_id).unwrap();
        gateway.store_pane_observations(&[], &authorized).unwrap();
    }
}
