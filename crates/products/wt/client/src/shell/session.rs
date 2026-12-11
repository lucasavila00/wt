use super::clipboard::ClipboardRelay;
use super::model::{Mode, ShellWorld};
use anyhow::{Context as _, Result};
#[cfg(test)]
use portable_pty::CommandBuilder;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_QUEUE: usize = 256;
const SCROLLBACK_ROWS: usize = 10_000;

enum SessionEvent {
    Output { token: u64, bytes: Vec<u8> },
    Closed { token: u64, error: Option<String> },
}

mod world_session;

use world_session::{pty_size, WorldSession};

pub(super) struct SessionSet {
    sessions: Vec<WorldSession>,
    control_dir: tempfile::TempDir,
    events: Option<Receiver<SessionEvent>>,
    sender: SyncSender<SessionEvent>,
    next_token: u64,
}

pub(super) struct StartTask {
    identity: super::model::WorldIdentity,
    result: Receiver<Result<WorldSession, String>>,
}

pub(super) struct StartedSession(WorldSession);

impl StartTask {
    pub(super) fn poll(&self) -> Option<Result<StartedSession, String>> {
        match self.result.try_recv() {
            Ok(Ok(session)) => Some(Ok(StartedSession(session))),
            Ok(Err(error)) => Some(Err(error)),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("world session worker stopped unexpectedly".into()))
            }
        }
    }

    pub(super) fn identity(&self) -> &super::model::WorldIdentity {
        &self.identity
    }
}

impl SessionSet {
    pub(super) fn start(worlds: &[ShellWorld], rows: u16, columns: u16) -> Result<Self> {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut set = Self {
            sessions: Vec::with_capacity(worlds.len()),
            control_dir: tempfile::tempdir().context("create SSH control socket directory")?,
            events: Some(events),
            sender: sender.clone(),
            next_token: 0,
        };
        for world in worlds {
            set.add_world(world, rows, columns)?;
        }
        Ok(set)
    }

    pub(super) fn drain_output(&mut self, active: usize) -> (bool, Vec<Vec<u8>>) {
        let mut changed = false;
        let mut clipboard_writes = Vec::new();
        let events = self.events.as_ref().expect("session event receiver exists");
        while let Ok(event) = events.try_recv() {
            changed = true;
            match event {
                SessionEvent::Output { token, bytes } => {
                    let Some(index) = self.token_index(token) else {
                        continue;
                    };
                    let writes = self.sessions[index].clipboard.process(&bytes);
                    if index == active {
                        clipboard_writes.extend(writes);
                    }
                    self.sessions[index].parser.process(&bytes);
                }
                SessionEvent::Closed { token, error } => {
                    let Some(index) = self.token_index(token) else {
                        continue;
                    };
                    self.sessions[index].mark_closed(error);
                }
            }
        }
        (changed, clipboard_writes)
    }

    pub(super) fn screen(&self, index: usize) -> &vt100::Screen {
        self.sessions[index].parser.screen()
    }

    pub(super) fn screens(&self) -> Vec<&vt100::Screen> {
        self.sessions
            .iter()
            .map(|session| session.parser.screen())
            .collect()
    }

    pub(super) fn closed_message(&self, index: usize) -> Option<&str> {
        self.sessions[index].closed_message.as_deref()
    }

    pub(super) fn start_reconnect(
        &mut self,
        index: usize,
        rows: u16,
        columns: u16,
    ) -> Result<StartTask> {
        let world = self.sessions[index].world.clone();
        self.start_world(&world, rows, columns)
    }

    pub(super) fn start_world(
        &mut self,
        world: &ShellWorld,
        rows: u16,
        columns: u16,
    ) -> Result<StartTask> {
        let token = self.next_token;
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("shell session token overflow");
        let world = world.clone();
        let identity = world.identity.clone();
        let control_path = self.control_path_for(token);
        let output_sender = self.sender.clone();
        let (sender, result) = mpsc::channel();
        thread::Builder::new()
            .name(format!("wt-shell-reconnect-{}", world.name))
            .spawn(move || {
                let started = WorldSession::start_ssh(
                    token,
                    &world,
                    control_path.clone(),
                    rows,
                    columns,
                    &output_sender,
                )
                .and_then(|mut session| {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
                    match wait_for_control_master(&world.name, &control_path, deadline) {
                        Ok(()) => Ok(session),
                        Err(error) => {
                            session.stop_without_joining_reader();
                            Err(error)
                        }
                    }
                })
                .map_err(|error| format!("{error:#}"));
                let _ = sender.send(started);
            })?;
        Ok(StartTask { identity, result })
    }

    pub(super) fn finish_reconnect(
        &mut self,
        identity: &super::model::WorldIdentity,
        started: StartedSession,
    ) -> bool {
        let Some(index) = self
            .sessions
            .iter()
            .position(|session| &session.world.identity == identity)
        else {
            return false;
        };
        self.sessions[index] = started.0;
        true
    }

    pub(super) fn finish_add(&mut self, started: StartedSession) -> bool {
        if self.world_index(&started.0.world).is_some() {
            return false;
        }
        self.sessions.push(started.0);
        true
    }

    pub(super) fn write(&mut self, index: usize, bytes: &[u8]) -> Result<()> {
        self.sessions[index]
            .writer
            .as_mut()
            .context("world terminal input is closed")?
            .write_all(bytes)
            .with_context(|| format!("write input to {}", self.sessions[index].name))?;
        self.sessions[index]
            .writer
            .as_mut()
            .expect("writer checked above")
            .flush()
            .with_context(|| format!("flush input to {}", self.sessions[index].name))
    }

    pub(super) fn resize(
        &mut self,
        mode: Mode,
        active: usize,
        rows: u16,
        columns: u16,
    ) -> Result<()> {
        let sessions: &mut [WorldSession] = match mode {
            Mode::Control => &mut self.sessions[..],
            Mode::World => &mut self.sessions[active..=active],
        };
        if sessions
            .iter()
            .all(|session| session.parser.screen().size() == (rows, columns))
        {
            return Ok(());
        }
        let size = pty_size(rows, columns);
        for session in sessions {
            if let Some(master) = session.master.as_ref() {
                master
                    .resize(size)
                    .with_context(|| format!("resize {} terminal", session.name))?;
            }
            session.parser.set_size(rows, columns);
        }
        Ok(())
    }

    pub(super) fn is_open(&self, index: usize) -> bool {
        self.sessions
            .get(index)
            .is_some_and(|session| session.closed_message.is_none())
    }

    pub(super) fn control_path(&self, index: usize) -> &Path {
        &self.sessions[index].control_path
    }

    pub(super) fn add_world(&mut self, world: &ShellWorld, rows: u16, columns: u16) -> Result<()> {
        let token = self.next_token;
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("shell session token overflow");
        let control_path = self.control_path_for(token);
        let session = match &world.ssh_notice {
            Some(notice) => {
                WorldSession::closed(token, world, control_path, rows, columns, notice.clone())
            }
            None => {
                WorldSession::start_ssh(token, world, control_path, rows, columns, &self.sender)?
            }
        };
        self.sessions.push(session);
        Ok(())
    }

    fn control_path_for(&self, token: u64) -> PathBuf {
        self.control_dir.path().join(token.to_string())
    }

    pub(super) fn reconcile(
        &mut self,
        worlds: &[ShellWorld],
        rows: u16,
        columns: u16,
    ) -> Result<()> {
        self.sessions.retain_mut(|session| {
            let present = worlds
                .iter()
                .any(|world| world.identity == session.world.identity);
            if !present {
                session.stop_without_joining_reader();
            }
            present
        });
        for world in worlds {
            if self.world_index(world).is_none() {
                self.add_world(world, rows, columns)?;
            }
        }
        self.sessions.sort_by_key(|session| {
            worlds
                .iter()
                .position(|world| world.identity == session.world.identity)
        });
        Ok(())
    }

    fn world_index(&self, world: &ShellWorld) -> Option<usize> {
        self.sessions
            .iter()
            .position(|session| session.world.identity == world.identity)
    }

    fn token_index(&self, token: u64) -> Option<usize> {
        self.sessions
            .iter()
            .position(|session| session.token == token)
    }
}

fn wait_for_control_master(alias: &str, control_path: &Path, deadline: Instant) -> Result<()> {
    while Instant::now() < deadline {
        if control_path.exists() {
            let status = Command::new("ssh")
                .args(["-S"])
                .arg(control_path)
                .args(["-o", "ProxyCommand=/bin/false", "-O", "check", "--", alias])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .context("check shell SSH connection")?;
            if status.success() {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(16));
    }
    anyhow::bail!("shell SSH connection was not ready before the connection deadline")
}

impl Drop for SessionSet {
    fn drop(&mut self) {
        self.events.take();
        self.sessions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::ShellModel;
    use super::super::session_viewport;
    use super::*;
    use crate::shell::control::PaneCard;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::layout::Rect;
    use std::time::{Duration, Instant};

    #[test]
    fn every_playback_attempt_gets_a_distinct_control_path() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let sessions = SessionSet {
            sessions: Vec::new(),
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 0,
        };

        assert_ne!(sessions.control_path_for(1), sessions.control_path_for(2));
    }

    #[test]
    fn world_view_resizes_only_the_active_session() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 2,
        };
        wait_for(&mut sessions, 0, "ready");
        wait_for(&mut sessions, 1, "ready");
        sessions.resize(Mode::World, 1, 10, 40).unwrap();
        assert_eq!(sessions.screen(0).size(), (4, 20));
        assert_eq!(sessions.screen(1).size(), (10, 40));
        sessions.write(1, b"hidden\r").unwrap();
        wait_for(&mut sessions, 1, "readyhidden");

        insta::assert_snapshot!(sessions.screen(0).contents(), @"ready");
        insta::assert_snapshot!(sessions.screen(1).contents(), @"readyhidden");

        sessions.resize(Mode::Control, 1, 4, 20).unwrap();
        assert_eq!(sessions.screen(0).size(), (4, 20));
        assert_eq!(sessions.screen(1).size(), (4, 20));
    }

    #[test]
    fn switching_to_control_and_live_layout_changes_leave_session_sizes_unchanged() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 2,
        };
        wait_for(&mut sessions, 0, "ready");
        wait_for(&mut sessions, 1, "ready");
        let area = Rect::new(0, 0, 100, 30);
        let mut model = ShellModel::new(vec![ShellWorld::from("one"), ShellWorld::from("two")]);
        let resize_to_viewport = |sessions: &mut SessionSet, model: &ShellModel| {
            let (rows, columns) = session_viewport(model, area);
            sessions.resize(model.mode(), model.active(), rows, columns)
        };

        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(sessions.screen(0).size(), (29, 100));
        assert_eq!(sessions.screen(1).size(), (29, 100));

        model.handle_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE), area);
        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(sessions.screen(0).size(), (29, 100));
        assert_eq!(sessions.screen(1).size(), (29, 100));

        model.handle_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE), area);
        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(sessions.screen(0).size(), (29, 100));
        assert_eq!(sessions.screen(1).size(), (29, 100));

        model.control_mut().set_panes(
            vec![
                PaneCard::context_error("local"),
                PaneCard::context_error("local"),
                PaneCard::context_error("local"),
            ],
            "updated".into(),
            area,
        );
        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(sessions.screen(0).size(), (29, 100));
        assert_eq!(sessions.screen(1).size(), (29, 100));
    }

    #[test]
    fn relays_clipboard_writes_only_from_the_active_session() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender: sender.clone(),
            next_token: 2,
        };
        wait_for(&mut sessions, 0, "ready");
        wait_for(&mut sessions, 1, "ready");
        let sequence = b"\x1b]52;c;Y29weQ==\x1b\\";
        let one = sessions.sessions[0].token;
        let two = sessions.sessions[1].token;

        sender
            .send(SessionEvent::Output {
                token: two,
                bytes: sequence.to_vec(),
            })
            .unwrap();
        assert!(sessions.drain_output(0).1.is_empty());
        sender
            .send(SessionEvent::Output {
                token: one,
                bytes: sequence.to_vec(),
            })
            .unwrap();
        assert_eq!(sessions.drain_output(0).1, vec![sequence.to_vec()]);
    }

    fn fake_session(token: u64, name: &str, sender: &SyncSender<SessionEvent>) -> WorldSession {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", r"stty -echo; printf '\033[2J\033[Hready'; cat"]);
        WorldSession::start(
            token,
            &ShellWorld::from(name),
            PathBuf::new(),
            command,
            4,
            20,
            sender,
        )
        .unwrap()
    }

    #[test]
    fn reconciliation_adds_removes_and_reorders_sessions() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 2,
        };
        let two = sessions.sessions[1].world.clone();
        let replacement = ShellWorld::from("one");
        let replacement_identity = replacement.identity.clone();

        sessions.reconcile(&[two, replacement], 4, 20).unwrap();

        assert_eq!(
            sessions
                .sessions
                .iter()
                .map(|session| session.name.as_str())
                .collect::<Vec<_>>(),
            vec!["two", "one"]
        );
        assert_eq!(sessions.sessions[1].world.identity, replacement_identity);
    }

    #[test]
    fn reconciliation_preserves_a_closed_session_for_manual_reconnect() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: vec![fake_session(0, "one", &sender)],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 1,
        };
        let world = sessions.sessions[0].world.clone();
        sessions.sessions[0].closed_message = Some("SSH connection closed".into());

        sessions.reconcile(&[world], 4, 20).unwrap();

        assert_eq!(sessions.sessions[0].token, 0);
        assert!(sessions.sessions[0].closed_message.is_some());
    }

    #[test]
    fn reconciliation_gives_a_blocked_world_a_closed_session() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = SessionSet {
            sessions: Vec::new(),
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 0,
        };
        let mut world = ShellWorld::from("blocked");
        world.ssh_notice = Some("SSH unavailable".into());

        sessions.reconcile(&[world], 4, 20).unwrap();

        assert_eq!(sessions.closed_message(0), Some("SSH unavailable"));
        assert!(!sessions.is_open(0));
    }

    #[test]
    fn child_exit_is_reported() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let world = ShellWorld::from("one");
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "exit 23"]);
        let session =
            WorldSession::start(0, &world, PathBuf::new(), command, 4, 20, &sender).unwrap();
        let mut sessions = SessionSet {
            sessions: vec![session],
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token: 1,
        };

        let deadline = Instant::now() + Duration::from_secs(2);
        while sessions.closed_message(0).is_none() && Instant::now() < deadline {
            sessions.drain_output(0);
            thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(
            sessions.closed_message(0),
            Some("SSH session ended: Exited with code 23")
        );
    }

    fn wait_for(sessions: &mut SessionSet, index: usize, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            sessions.drain_output(index);
            if sessions.screen(index).contents() == expected {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "session did not render {expected:?}; rendered {:?}",
            sessions.screen(index).contents()
        );
    }

    #[test]
    fn relays_complete_osc52_writes_across_output_chunks() {
        let mut relay = ClipboardRelay::default();

        assert!(relay.process(b"before\x1b]52;c;Y29").is_empty());
        assert_eq!(
            relay.process(b"weQ==\x1b\\after"),
            vec![b"\x1b]52;c;Y29weQ==\x1b\\".to_vec()]
        );
        assert_eq!(
            relay.process(b"\x1b]52;c;Y29weQ==\x07"),
            vec![b"\x1b]52;c;Y29weQ==\x07".to_vec()]
        );
    }

    #[test]
    fn does_not_relay_other_osc_sequences_or_clipboard_reads() {
        let mut relay = ClipboardRelay::default();

        assert!(relay.process(b"\x1b]2;window title\x07").is_empty());
        assert!(relay.process(b"\x1b]52;c;?\x1b\\").is_empty());
    }
}
