use super::control::PaneCard;
use super::refresh::WorldSnapshot;
use super::session::HomeGuard;
use super::*;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::sync::mpsc;

#[test]
fn world_view_reserves_the_top_row() {
    assert_eq!(world_rows(24), 23);
    assert_eq!(world_rows(1), 1);
    assert_eq!(world_area(Rect::new(0, 0, 80, 24)), Rect::new(0, 1, 80, 23));
}

#[test]
fn session_viewport_is_the_world_view_in_every_mode() {
    let area = Rect::new(0, 0, 100, 30);
    let mut model = ShellModel::new(vec!["local.one".into()]);

    assert_eq!(session_viewport(&model, area), (29, 100));
    assert_eq!(
        session_viewport(&model, Rect::new(0, 0, 400, 40)),
        (39, 400)
    );
    model.show_worlds();
    assert_eq!(session_viewport(&model, area), (29, 100));
    model.control_mut().set_panes(
        vec![
            PaneCard::context_error("local"),
            PaneCard::context_error("local"),
        ],
        "updated".into(),
        area,
    );
    assert_eq!(session_viewport(&model, area), (29, 100));
    model.handle_key(
        crossterm::event::KeyEvent::new(crossterm::event::KeyCode::F(5), KeyModifiers::NONE),
        area,
    );
    assert_eq!(session_viewport(&model, area), (29, 100));
}

#[test]
fn mouse_input_skips_the_bar_and_is_translated_to_world_rows() {
    let area = Rect::new(0, 0, 80, 24);

    assert_eq!(world_mouse(mouse(4, 0), area), None);
    assert_eq!(world_mouse(mouse(4, 1), area).unwrap().row, 0);
    assert_eq!(world_mouse(mouse(4, 23), area).unwrap().row, 22);
}

fn mouse(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn failed_generation_sync_leaves_model_and_sessions_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let _home = HomeGuard::set(temp.path());
    let config = wt_client::config::ClientConfig {
        contexts: vec![wt_client::config::Context {
            name: "local".into(),
            kind: wt_client::config::ContextKind::BareMetalLocal,
        }],
    };
    let kept = ShellWorld::test("local.kept", 1);
    let mut model = ShellModel::new(vec![kept.clone()]);
    let preset = wt_control_protocol::ResourceCapacity {
        reserved: wt_control_protocol::Resources {
            vcpus: 3,
            memory_mib: 3072,
            disk_gib: 5,
        },
        total: Default::default(),
    };
    model.control_mut().set_capacity(preset);
    let mut sessions = SessionSet::start(4, 20).unwrap();

    let mut broken = ShellWorld::test("local.broken", 2).source;
    broken.world.ssh.as_mut().unwrap().host_keys.clear();
    let result = apply_generation(
        &config,
        &mut sessions,
        &mut model,
        vec![broken],
        Default::default(),
        Default::default(),
        4,
        20,
    );

    assert!(result.is_err());
    assert_eq!(model.worlds().len(), 1);
    assert_eq!(model.worlds()[0].name, "local.kept");
    assert_eq!(model.control().capacity(), preset);
    assert!(!sessions.is_connected(&kept.identity));
}

#[test]
fn local_mutation_invalidates_an_older_refresh() {
    let (sender, updates) = mpsc::sync_channel(1);
    sender
        .send(WorldSnapshot {
            generation: 4,
            worlds: Vec::new(),
            capacity: Default::default(),
            capacities: Default::default(),
            failures: Vec::new(),
        })
        .unwrap();

    assert!(take_current_snapshot(&updates, 5).is_none());
}
