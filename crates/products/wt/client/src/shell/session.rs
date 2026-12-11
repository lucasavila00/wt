use super::clipboard::ClipboardRelay;
use super::model::{Mode, ShellModel, ShellWorld, WorldIdentity};
use anyhow::{Context as _, Result};
#[cfg(test)]
use portable_pty::CommandBuilder;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use wt_client::config::ClientConfig;

const OUTPUT_QUEUE: usize = 256;
const SCROLLBACK_ROWS: usize = 10_000;

enum SessionEvent {
    Output { token: u64, bytes: Vec<u8> },
    Closed { token: u64, error: Option<String> },
}

mod world_session;

use world_session::{pty_size, WorldSession};

/// Playback sessions by world identity. A world with no entry has no
/// session yet (its generation has no SSH alias for it, or it has not
/// been opened since it gained one); `screen` falls back to `blank`.
pub(super) struct SessionSet {
    sessions: HashMap<WorldIdentity, WorldSession>,
    blank: vt100::Parser,
    control_dir: tempfile::TempDir,
    events: Option<Receiver<SessionEvent>>,
    sender: SyncSender<SessionEvent>,
    next_token: u64,
}

impl SessionSet {
    pub(super) fn start(rows: u16, columns: u16) -> Result<Self> {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        Ok(Self {
            sessions: HashMap::new(),
            blank: vt100::Parser::new(rows, columns, SCROLLBACK_ROWS),
            control_dir: tempfile::tempdir().context("create SSH control socket directory")?,
            events: Some(events),
            sender,
            next_token: 0,
        })
    }

    pub(super) fn drain_output(&mut self, active: Option<&WorldIdentity>) -> (bool, Vec<Vec<u8>>) {
        let mut changed = false;
        let mut clipboard_writes = Vec::new();
        let events = self.events.as_ref().expect("session event receiver exists");
        while let Ok(event) = events.try_recv() {
            changed = true;
            match event {
                SessionEvent::Output { token, bytes } => {
                    let Some(session) = self.sessions.values_mut().find(|s| s.token == token)
                    else {
                        continue;
                    };
                    let writes = session.clipboard.process(&bytes);
                    if Some(&session.world.identity) == active {
                        clipboard_writes.extend(writes);
                    }
                    session.parser.process(&bytes);
                }
                SessionEvent::Closed { token, error } => {
                    if let Some(session) = self.sessions.values_mut().find(|s| s.token == token) {
                        session.mark_closed(error);
                    }
                }
            }
        }
        (changed, clipboard_writes)
    }

    pub(super) fn screen(&self, world: &ShellWorld) -> &vt100::Screen {
        self.sessions
            .get(&world.identity)
            .map_or_else(|| self.blank.screen(), |session| session.parser.screen())
    }

    pub(super) fn screens(&self, worlds: &[ShellWorld]) -> Vec<&vt100::Screen> {
        worlds.iter().map(|world| self.screen(world)).collect()
    }

    pub(super) fn closed_message(&self, identity: &WorldIdentity) -> Option<&str> {
        self.sessions
            .get(identity)
            .and_then(|session| session.closed_message.as_deref())
    }

    pub(super) fn is_connected(&self, identity: &WorldIdentity) -> bool {
        self.sessions
            .get(identity)
            .is_some_and(|session| session.is_connected())
    }

    pub(super) fn control_path(&self, identity: &WorldIdentity) -> Option<&Path> {
        self.sessions
            .get(identity)
            .map(|session| session.control_path.as_path())
    }

    /// Start this world's session if it has none or a closed one and the
    /// current generation has an SSH alias for it. A connected session
    /// is reused and updated to the current generation's world.
    pub(super) fn ensure_session(
        &mut self,
        world: &ShellWorld,
        rows: u16,
        columns: u16,
    ) -> Result<()> {
        if self.is_connected(&world.identity) {
            if let Some(session) = self.sessions.get_mut(&world.identity) {
                session.world = world.clone();
                session.name = world.name.clone();
            }
            return Ok(());
        }
        if wt_client::ssh::has_alias(&world.source) {
            let token = self.next_token();
            let session = WorldSession::start_ssh(
                token,
                world,
                self.control_path_for(token),
                rows,
                columns,
                &self.sender,
            )?;
            self.sessions.insert(world.identity.clone(), session);
        } else if let Some(session) = self.sessions.get_mut(&world.identity) {
            session.world = world.clone();
            session.name = world.name.clone();
        }
        Ok(())
    }

    pub(super) fn write(&mut self, identity: &WorldIdentity, bytes: &[u8]) -> Result<()> {
        let session = self
            .sessions
            .get_mut(identity)
            .context("world terminal input is closed")?;
        let name = session.name.clone();
        session
            .writer
            .as_mut()
            .context("world terminal input is closed")?
            .write_all(bytes)
            .with_context(|| format!("write input to {name}"))?;
        session
            .writer
            .as_mut()
            .expect("writer checked above")
            .flush()
            .with_context(|| format!("flush input to {name}"))
    }

    pub(super) fn resize(
        &mut self,
        mode: Mode,
        active: Option<&WorldIdentity>,
        rows: u16,
        columns: u16,
    ) -> Result<()> {
        self.blank.set_size(rows, columns);
        let targets: Vec<&mut WorldSession> = match mode {
            Mode::Control => self.sessions.values_mut().collect(),
            Mode::World => active
                .and_then(|identity| self.sessions.get_mut(identity))
                .into_iter()
                .collect(),
        };
        if targets
            .iter()
            .all(|session| session.parser.screen().size() == (rows, columns))
        {
            return Ok(());
        }
        let size = pty_size(rows, columns);
        for session in targets {
            if let Some(master) = session.master.as_ref() {
                master
                    .resize(size)
                    .with_context(|| format!("resize {} terminal", session.name))?;
            }
            session.parser.set_size(rows, columns);
        }
        Ok(())
    }

    /// Bring sessions in line with a new generation: drop removed
    /// worlds, update kept sessions to the generation's worlds, and
    /// start sessions for worlds that have an SSH alias and none yet.
    pub(super) fn reconcile(
        &mut self,
        worlds: &[ShellWorld],
        rows: u16,
        columns: u16,
    ) -> Result<()> {
        self.sessions.retain(|identity, session| {
            if worlds.iter().any(|world| &world.identity == identity) {
                true
            } else {
                session.stop_without_joining_reader();
                false
            }
        });
        for world in worlds {
            match self.sessions.get_mut(&world.identity) {
                Some(session) => {
                    session.world = world.clone();
                    session.name = world.name.clone();
                }
                None if wt_client::ssh::has_alias(&world.source) => {
                    let token = self.next_token();
                    let session = WorldSession::start_ssh(
                        token,
                        world,
                        self.control_path_for(token),
                        rows,
                        columns,
                        &self.sender,
                    )?;
                    self.sessions.insert(world.identity.clone(), session);
                }
                None => {}
            }
        }
        Ok(())
    }

    fn next_token(&mut self) -> u64 {
        let token = self.next_token;
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("shell session token overflow");
        token
    }

    fn control_path_for(&self, token: u64) -> PathBuf {
        self.control_dir.path().join(token.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
/// Apply one generation of worlds: publish the SSH inventory for exactly
/// this list first, then bring sessions and model in line with it. On
/// sync failure nothing changes and the error is returned.
pub(super) fn apply_generation(
    config: &ClientConfig,
    sessions: &mut SessionSet,
    model: &mut ShellModel,
    worlds: Vec<wt_client::inventory::ContextWorld>,
    capacity: wt_control_protocol::ResourceCapacity,
    capacities: std::collections::BTreeMap<String, wt_control_protocol::ResourceCapacity>,
    rows: u16,
    columns: u16,
) -> Result<(), String> {
    wt_client::ssh::sync(config, &worlds)
        .map_err(|error| format!("SSH inventory synchronization failed: {error:#}"))?;
    let shell_worlds = super::shell_worlds(&worlds);
    sessions
        .reconcile(&shell_worlds, rows, columns)
        .map_err(|error| format!("{error:#}"))?;
    model.reconcile_worlds(shell_worlds);
    model.control_mut().set_capacity(capacity);
    model.control_mut().set_capacities(capacities);
    Ok(())
}

impl Drop for SessionSet {
    fn drop(&mut self) {
        self.events.take();
        self.sessions.clear();
    }
}

#[cfg(test)]
static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(super) fn lock_home() -> std::sync::MutexGuard<'static, ()> {
    HOME_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Holds `HOME_LOCK` with `HOME` set to `home` and restores the previous
/// `HOME` on drop, before the lock is released. Declare it after the
/// tempdir passed to `set` so the previous `HOME` is back in place before
/// that directory is deleted: portable-pty spawns use the `HOME` snapshot
/// in their `CommandBuilder` as the working directory, so a leaked `HOME`
/// pointing at a deleted tempdir fails unrelated PTY spawns with ENOENT.
/// Tests that spawn a PTY must hold `lock_home` from constructing their
/// `CommandBuilder` until the spawn returns, for the same reason.
#[cfg(test)]
pub(super) struct HomeGuard {
    previous: Option<std::ffi::OsString>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl HomeGuard {
    pub(super) fn set(home: &std::path::Path) -> Self {
        let lock = lock_home();
        let previous = std::env::var_os("HOME");
        std::env::set_var("HOME", home);
        Self {
            previous,
            _lock: lock,
        }
    }
}

#[cfg(test)]
impl Drop for HomeGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(previous) => std::env::set_var("HOME", previous),
            None => std::env::remove_var("HOME"),
        }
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
    use std::thread;
    use std::time::{Duration, Instant};
    use wt_control_protocol::WorldStatus;

    fn make_session_set(
        sessions: Vec<WorldSession>,
        events: Receiver<SessionEvent>,
        sender: SyncSender<SessionEvent>,
    ) -> SessionSet {
        let next_token = sessions.iter().map(|s| s.token + 1).max().unwrap_or(0);
        SessionSet {
            sessions: sessions
                .into_iter()
                .map(|session| (session.world.identity.clone(), session))
                .collect(),
            blank: vt100::Parser::new(4, 20, SCROLLBACK_ROWS),
            control_dir: tempfile::tempdir().unwrap(),
            events: Some(events),
            sender,
            next_token,
        }
    }

    fn identity_of(sessions: &SessionSet, name: &str) -> WorldIdentity {
        sessions
            .sessions
            .values()
            .find(|session| session.name == name)
            .unwrap_or_else(|| panic!("no session named {name}"))
            .world
            .identity
            .clone()
    }

    fn screen_of<'a>(sessions: &'a SessionSet, name: &str) -> &'a vt100::Screen {
        let session = sessions
            .sessions
            .values()
            .find(|session| session.name == name)
            .unwrap_or_else(|| panic!("no session named {name}"));
        session.parser.screen()
    }

    #[test]
    fn every_playback_attempt_gets_a_distinct_control_path() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let sessions = make_session_set(Vec::new(), events, sender);

        assert_ne!(sessions.control_path_for(1), sessions.control_path_for(2));
    }

    #[test]
    fn world_view_resizes_only_the_active_session() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(
            vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            events,
            sender,
        );
        wait_for(&mut sessions, "one", "ready");
        wait_for(&mut sessions, "two", "ready");
        let two = identity_of(&sessions, "two");
        sessions.resize(Mode::World, Some(&two), 10, 40).unwrap();
        assert_eq!(screen_of(&sessions, "one").size(), (4, 20));
        assert_eq!(screen_of(&sessions, "two").size(), (10, 40));
        sessions.write(&two, b"hidden\r").unwrap();
        wait_for(&mut sessions, "two", "readyhidden");

        insta::assert_snapshot!(screen_of(&sessions, "one").contents(), @"ready");
        insta::assert_snapshot!(screen_of(&sessions, "two").contents(), @"readyhidden");

        sessions.resize(Mode::Control, Some(&two), 4, 20).unwrap();
        assert_eq!(screen_of(&sessions, "one").size(), (4, 20));
        assert_eq!(screen_of(&sessions, "two").size(), (4, 20));
    }

    #[test]
    fn switching_to_control_and_live_layout_changes_leave_session_sizes_unchanged() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(
            vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            events,
            sender,
        );
        wait_for(&mut sessions, "one", "ready");
        wait_for(&mut sessions, "two", "ready");
        let area = Rect::new(0, 0, 100, 30);
        let mut model = ShellModel::new(vec![ShellWorld::from("one"), ShellWorld::from("two")]);
        let resize_to_viewport = |sessions: &mut SessionSet, model: &ShellModel| {
            let (rows, columns) = session_viewport(model, area);
            sessions.resize(model.mode(), model.active_identity(), rows, columns)
        };

        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(screen_of(&sessions, "one").size(), (29, 100));
        assert_eq!(screen_of(&sessions, "two").size(), (29, 100));

        model.handle_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE), area);
        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(screen_of(&sessions, "one").size(), (29, 100));
        assert_eq!(screen_of(&sessions, "two").size(), (29, 100));

        model.handle_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE), area);
        resize_to_viewport(&mut sessions, &model).unwrap();
        assert_eq!(screen_of(&sessions, "one").size(), (29, 100));
        assert_eq!(screen_of(&sessions, "two").size(), (29, 100));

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
        assert_eq!(screen_of(&sessions, "one").size(), (29, 100));
        assert_eq!(screen_of(&sessions, "two").size(), (29, 100));
    }

    #[test]
    fn relays_clipboard_writes_only_from_the_active_session() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(
            vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            events,
            sender.clone(),
        );
        wait_for(&mut sessions, "one", "ready");
        wait_for(&mut sessions, "two", "ready");
        let sequence = b"\x1b]52;c;Y29weQ==\x1b\\";
        let one = identity_of(&sessions, "one");
        let two = sessions
            .sessions
            .get(&identity_of(&sessions, "two"))
            .unwrap()
            .token;

        sender
            .send(SessionEvent::Output {
                token: two,
                bytes: sequence.to_vec(),
            })
            .unwrap();
        assert!(sessions.drain_output(Some(&one)).1.is_empty());
        sender
            .send(SessionEvent::Output {
                token: one_token(&sessions, &one),
                bytes: sequence.to_vec(),
            })
            .unwrap();
        assert_eq!(sessions.drain_output(Some(&one)).1, vec![sequence.to_vec()]);
    }

    fn one_token(sessions: &SessionSet, identity: &WorldIdentity) -> u64 {
        sessions.sessions.get(identity).unwrap().token
    }

    fn fake_session(token: u64, name: &str, sender: &SyncSender<SessionEvent>) -> WorldSession {
        let _home_lock = lock_home();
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
    fn reconciliation_removes_and_updates_sessions() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(
            vec![
                fake_session(0, "one", &sender),
                fake_session(1, "two", &sender),
            ],
            events,
            sender,
        );
        let old_one = identity_of(&sessions, "one");
        let two = sessions
            .sessions
            .get(&identity_of(&sessions, "two"))
            .unwrap()
            .world
            .clone();
        let mut replacement = ShellWorld::from("one");
        replacement.source.world.ssh = None;
        let replacement_identity = replacement.identity.clone();

        sessions
            .reconcile(&[two.clone(), replacement], 4, 20)
            .unwrap();

        assert!(!sessions.sessions.contains_key(&old_one));
        assert_eq!(sessions.sessions.get(&two.identity).unwrap().world, two);
        assert!(!sessions.sessions.contains_key(&replacement_identity));
    }

    #[test]
    fn reconciliation_preserves_a_closed_session_for_manual_reconnect() {
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(vec![fake_session(0, "one", &sender)], events, sender);
        let world = sessions.sessions.values().next().unwrap().world.clone();
        sessions
            .sessions
            .get_mut(&world.identity)
            .unwrap()
            .closed_message = Some("SSH connection closed".into());

        sessions
            .reconcile(std::slice::from_ref(&world), 4, 20)
            .unwrap();

        let session = sessions.sessions.get(&world.identity).unwrap();
        assert_eq!(session.token, 0);
        assert!(session.closed_message.is_some());
    }

    #[test]
    fn ensure_session_starts_a_world_that_gained_an_alias() {
        let _home_lock = lock_home();
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let mut sessions = make_session_set(Vec::new(), events, sender);
        let mut world = ShellWorld::test("local.alpha", 1);
        world.source.world.status = WorldStatus::Provisioning;
        world.source.world.ssh = None;

        sessions
            .reconcile(std::slice::from_ref(&world), 4, 20)
            .unwrap();
        assert!(!sessions.is_connected(&world.identity));
        assert!(sessions.closed_message(&world.identity).is_none());

        let ssh = ShellWorld::test("local.alpha", 2).source.world.ssh;
        world.source.world.status = WorldStatus::Running;
        world.source.world.ssh = ssh;
        sessions.ensure_session(&world, 4, 20).unwrap();
        assert!(sessions.is_connected(&world.identity));
        let first_token = sessions.sessions.get(&world.identity).unwrap().token;

        sessions
            .sessions
            .get_mut(&world.identity)
            .unwrap()
            .mark_closed(None);
        sessions.ensure_session(&world, 4, 20).unwrap();
        assert!(sessions.is_connected(&world.identity));
        assert_ne!(
            sessions.sessions.get(&world.identity).unwrap().token,
            first_token
        );
    }

    #[test]
    fn child_exit_is_reported() {
        let _home_lock = lock_home();
        let (sender, events) = mpsc::sync_channel(OUTPUT_QUEUE);
        let world = ShellWorld::from("one");
        let identity = world.identity.clone();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "exit 23"]);
        let session =
            WorldSession::start(0, &world, PathBuf::new(), command, 4, 20, &sender).unwrap();
        let mut sessions = make_session_set(vec![session], events, sender);

        let deadline = Instant::now() + Duration::from_secs(2);
        while sessions.closed_message(&identity).is_none() && Instant::now() < deadline {
            sessions.drain_output(None);
            thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(
            sessions.closed_message(&identity),
            Some("SSH session ended: Exited with code 23")
        );
    }

    fn wait_for(sessions: &mut SessionSet, name: &str, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            sessions.drain_output(None);
            if sessions
                .sessions
                .values()
                .find(|session| session.name == name)
                .unwrap()
                .parser
                .screen()
                .contents()
                == expected
            {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "session did not render {expected:?}; rendered {:?}",
            sessions
                .sessions
                .values()
                .find(|session| session.name == name)
                .unwrap()
                .parser
                .screen()
                .contents()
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
