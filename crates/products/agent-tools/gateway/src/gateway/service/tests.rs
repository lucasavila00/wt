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
        .contains("agent tools are inactive for this world"));

    assert!(
        gateway
            .control(ControlRequest::ActivateWorld {
                world_id: world_uuid.to_string(),
            })
            .unwrap()
            .ok
    );
    let authorized = gateway.authorize(&request, world_id).unwrap();
    gateway
        .store_pane_observations(&[], &authorized)
        .unwrap();
}
