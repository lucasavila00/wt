use super::*;
use wt_control_protocol::{PaneCell, PaneColor, PaneCursor, PaneRender};

/// A frame whose rows are `lines`, with a blank continuation cell after each
/// double-width character, as the server builds it.
fn frame(lines: &[&str], columns: u16) -> PaneFrame {
    let mut cells = Vec::new();
    for line in lines {
        let mut row = Vec::new();
        for character in line.chars() {
            let text = character.to_string();
            let width = text.width();
            row.push(cell(&text));
            if width == 2 {
                row.push(cell(" "));
            }
        }
        row.resize_with(usize::from(columns), || cell(" "));
        cells.extend(row);
    }
    PaneFrame {
        rows: u16::try_from(lines.len()).unwrap(),
        columns,
        cells,
        cursor: None,
    }
}

fn cell(text: &str) -> PaneCell {
    PaneCell {
        text: text.to_owned(),
        foreground: PaneColor::Default,
        background: PaneColor::Default,
        bold: false,
        italic: false,
        underlined: false,
        inverse: false,
    }
}

fn pane(pane_id: &str, window_index: i64, window_name: &str) -> PaneObservation {
    PaneObservation {
        world_id: uuid::Uuid::nil().into(),
        world_name: WorldName::parse("dev").unwrap(),
        created_at_unix_ms: 0,
        tmux_session: SESSION.to_owned(),
        pane_id: pane_id.to_owned(),
        cwd: "/home/wt/aula".to_owned(),
        render: PaneRender {
            window_index,
            window_name: window_name.to_owned(),
            frame: frame(&["$"], 80),
        },
    }
}

#[test]
fn splits_pane_targets_at_the_first_colon() {
    assert_eq!(split_target("dev:opencode").unwrap(), ("dev", "opencode"));
    assert_eq!(split_target("local.dev:%3").unwrap(), ("local.dev", "%3"));
    assert_eq!(split_target("dev:a:b").unwrap(), ("dev", "a:b"));
    insta::assert_snapshot!(
        split_target("dev").unwrap_err(),
        @r#"pane target must be [CONTEXT.]WORLD:WINDOW, got "dev""#
    );
    split_target(":0").unwrap_err();
    split_target("dev:").unwrap_err();
}

#[test]
fn selects_panes_by_id_index_or_name() {
    let panes = [
        pane("%1", 0, "opencode"),
        pane("%2", 1, "bash"),
        pane("%3", 2, "bash"),
    ];
    assert_eq!(select(&panes, "%2", "local.dev").unwrap().pane_id, "%2");
    assert_eq!(select(&panes, "0", "local.dev").unwrap().pane_id, "%1");
    assert_eq!(
        select(&panes, "opencode", "local.dev").unwrap().pane_id,
        "%1"
    );
    insta::assert_snapshot!(
        select(&panes, "bash", "local.dev").unwrap_err(),
        @"pane local.dev:bash is ambiguous; use one of local.dev:%2, local.dev:%3"
    );
    insta::assert_snapshot!(
        select(&panes, "vim", "local.dev").unwrap_err(),
        @"no pane local.dev:vim; run `wt pane ls` to see the panes WT observes"
    );
}

#[test]
fn send_show_change_detection_sees_text_and_color_changes() {
    let before = pane("%1", 0, "opencode").render;
    assert!(!screen_changed(&before, &before.clone()));

    let mut typed = before.clone();
    typed.frame.cells[0].text = "/".to_owned();
    assert!(screen_changed(&before, &typed));

    let mut highlighted = before.clone();
    highlighted.frame.cells[0].inverse = true;
    assert!(screen_changed(&before, &highlighted));
}

#[test]
fn screen_text_keeps_wide_characters_whole_and_trims_rows() {
    let frame = frame(&["日本 ok", "   ", "> done  "], 12);
    assert_eq!(screen_lines(&frame), ["日本 ok", "", "> done"]);
}

#[test]
fn wait_condition_needs_an_unchanged_screen_for_the_quiet_period() {
    let start = Instant::now();
    let mut condition = Condition::new(Some(Duration::from_secs(5)), None, start);
    let working = frame(&["working"], 12);
    let done = frame(&["done"], 12);

    assert!(!condition.met(&working, start));
    assert!(!condition.met(&done, start + Duration::from_secs(4)));
    assert!(!condition.met(&done, start + Duration::from_secs(8)));
    assert!(condition.met(&done, start + Duration::from_secs(9)));

    // A highlight-only move changes the screen, so it restarts the wait.
    let mut highlighted = done.clone();
    highlighted.cells[0].inverse = true;
    assert!(!condition.met(&highlighted, start + Duration::from_secs(10)));
    assert!(condition.met(&highlighted, start + Duration::from_secs(15)));
}

#[test]
fn wait_condition_returns_as_soon_as_a_line_matches() {
    let start = Instant::now();
    let until = regex::Regex::new(r"^>").unwrap();
    let mut condition = Condition::new(Some(Duration::from_secs(60)), Some(until), start);

    assert!(!condition.met(&frame(&["thinking"], 12), start));
    assert!(condition.met(&frame(&["result", "> "], 12), start));
}

#[test]
fn screen_json_exposes_cursor_and_cell_styling() {
    let mut observation = pane("%1", 0, "opencode");
    let mut frame = frame(&["ab> ", "next"], 8);
    for styled in &mut frame.cells[0..2] {
        styled.foreground = PaneColor::Indexed { index: 1 };
        styled.bold = true;
    }
    frame.cells[2].inverse = true;
    frame.cursor = Some(PaneCursor { row: 0, column: 2 });
    observation.render.frame = frame;

    insta::assert_snapshot!(
        serde_json::to_string_pretty(&screen_json(&observation, "local.dev:%1".into())).unwrap(),
        @r###"
        {
          "target": "local.dev:%1",
          "pane_id": "%1",
          "cwd": "/home/wt/aula",
          "rows": 2,
          "columns": 8,
          "cursor": {
            "row": 0,
            "column": 2
          },
          "fingerprint": "b760ab3a3d5f376928b04714ab0d9c204bb9b98ba978873acdf9d30e95e19046",
          "lines": [
            "ab>",
            "next"
          ],
          "styled_lines": [
            [
              {
                "text": "ab",
                "foreground": {
                  "kind": "indexed",
                  "index": 1
                },
                "bold": true
              },
              {
                "text": ">",
                "inverse": true
              }
            ],
            [
              {
                "text": "next"
              }
            ]
          ]
        }
        "###
    );
}

#[test]
fn styled_lines_match_the_plain_text_and_group_equal_styles() {
    let mut frame = frame(&["日本 ok", "   "], 12);
    // The cell after the two wide characters: a styled space between them
    // and the following text.
    frame.cells[4].background = PaneColor::Rgb {
        red: 1,
        green: 2,
        blue: 3,
    };

    let styled = styled_lines(&frame);
    let joined = styled
        .iter()
        .map(|row| {
            row.iter()
                .map(|segment| segment.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(joined, screen_lines(&frame));
    assert_eq!(styled[0].len(), 3);
    assert!(styled[1].is_empty());
}

#[test]
fn fingerprint_changes_with_styling_and_cursor_not_just_text() {
    let base = frame(&["pick"], 8);
    let mut highlighted = base.clone();
    highlighted.cells[0].inverse = true;
    let mut cursored = base.clone();
    cursored.cursor = Some(PaneCursor { row: 0, column: 3 });

    assert_eq!(fingerprint(&base), fingerprint(&base.clone()));
    assert_ne!(fingerprint(&base), fingerprint(&highlighted));
    assert_ne!(fingerprint(&base), fingerprint(&cursored));
}

#[test]
fn lists_panes_as_targets() {
    let panes = [
        ("local", pane("%1", 0, "opencode")),
        ("local", pane("%2", 1, "bash")),
    ];
    insta::assert_snapshot!(format_list(&panes), @"
    TARGET        WINDOW      SIZE  CWD
    local.dev:%1  0:opencode  80x1  /home/wt/aula
    local.dev:%2  1:bash      80x1  /home/wt/aula
    ");
}
