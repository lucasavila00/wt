mod service;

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
