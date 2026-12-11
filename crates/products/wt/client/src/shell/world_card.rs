use super::control::{PaneCard, PaneCardIdentity, PaneCardKind};
use super::model::ShellWorld;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Color;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget};

const MAX_PANE_ROWS: usize = 6;

pub(super) fn status(world: &ShellWorld) -> (&'static str, Color, String) {
    match world.status {
        wt_control_protocol::WorldStatus::Running => ("󰐊", Color::Green, "RUNNING".to_owned()),
        wt_control_protocol::WorldStatus::Provisioning => {
            ("󰔟", Color::Yellow, "PROVISIONING".to_owned())
        }
        wt_control_protocol::WorldStatus::Stopped => ("󰅖", Color::Reset, "STOPPED".to_owned()),
        wt_control_protocol::WorldStatus::Destroying => {
            ("󰩹", Color::Yellow, "DESTROYING".to_owned())
        }
        wt_control_protocol::WorldStatus::Error => ("󰅚", Color::Red, "ERROR".to_owned()),
    }
}

pub(super) fn pane_lines(world: &ShellWorld, cards: &[PaneCard]) -> Vec<Line<'static>> {
    let lines = cards
        .iter()
        .filter_map(|card| {
            let PaneCardIdentity::Observation { .. } = &card.identity else {
                return None;
            };
            let PaneCardKind::Observation { render, .. } = &card.kind else {
                return None;
            };
            belongs_to_world(card, world).then(|| {
                Line::from(vec![
                    Span::styled("Pane · window ", super::render::muted_style()),
                    Span::raw(format!("“{}”", render.window_name)),
                ])
            })
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        vec![Line::styled(
            "No observed Byobu panes",
            super::render::muted_style(),
        )]
    } else {
        lines
    }
}

fn bounded_pane_lines(lines: &[Line<'static>], maximum: usize) -> Vec<Line<'static>> {
    if lines.len() <= maximum {
        return lines.to_vec();
    }
    if maximum == 0 {
        return Vec::new();
    }
    let shown = maximum - 1;
    let hidden = lines.len() - shown;
    let mut visible = lines[..shown].to_vec();
    visible.push(Line::styled(
        format!("+{hidden} more panes"),
        super::render::muted_style(),
    ));
    visible
}

fn belongs_to_world(card: &PaneCard, world: &ShellWorld) -> bool {
    matches!(
        &card.identity,
        PaneCardIdentity::Observation {
            context, world_id, ..
        } if context == &world.identity.context && world_id == &world.identity.world_id
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    buffer: &mut Buffer,
    area: Rect,
    icon: &str,
    color: Color,
    status: &str,
    name: &str,
    resources: &str,
    detail: Option<&str>,
    live_details: &[Line<'static>],
    selected: bool,
    footer: &str,
    show_actions: bool,
) {
    let mut block = Block::new()
        .borders(Borders::ALL)
        .border_style(super::render::selected_card_border_style(selected))
        .title(Span::styled(
            format!(" {icon} {status} "),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ));
    if show_actions {
        block = block.title(
            Line::styled(
                super::world_menu::CARD_LABEL,
                Style::new().add_modifier(Modifier::BOLD),
            )
            .alignment(Alignment::Right),
        );
    }
    let inner = block.inner(area);
    block.render(area, buffer);
    let mut lines = vec![
        Line::from(name.to_owned()),
        Line::from(resources.to_owned()),
    ];
    if let Some(detail) = detail {
        lines.push(Line::from(detail.to_owned()));
    }
    let maximum_live_rows = usize::from(inner.height)
        .saturating_sub(lines.len())
        .saturating_sub(1)
        .min(MAX_PANE_ROWS);
    lines.extend(bounded_pane_lines(live_details, maximum_live_rows));
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(inner);
    Paragraph::new(lines).render(rows[0], buffer);
    Paragraph::new(footer)
        .style(super::render::muted_style())
        .render(rows[1], buffer);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(world: &ShellWorld, pane_id: &str) -> PaneCard {
        let window_index = pane_id.trim_start_matches('%').parse().unwrap();
        let window_name = match window_index {
            1 => "shell".to_owned(),
            2 => "make".to_owned(),
            _ => format!("window-{window_index}"),
        };
        PaneCard {
            identity: PaneCardIdentity::Observation {
                context: world.identity.context.clone(),
                world_id: world.identity.world_id,
                tmux_session: "wt-host".into(),
                pane_id: pane_id.into(),
            },
            context: world.identity.context.clone(),
            created_at_unix_ms: Some(1),
            kind: PaneCardKind::Observation {
                world_name: world.world_name.to_string(),
                cwd: "/home/wt".into(),
                render: wt_control_protocol::PaneRender {
                    window_index,
                    window_name,
                    frame: wt_control_protocol::PaneFrame {
                        rows: 1,
                        columns: 1,
                        cells: vec![wt_control_protocol::PaneCell {
                            text: "C".into(),
                            foreground: wt_control_protocol::PaneColor::Default,
                            background: wt_control_protocol::PaneColor::Default,
                            bold: false,
                            italic: false,
                            underlined: false,
                            inverse: false,
                        }],
                        cursor: None,
                    },
                },
            },
        }
    }

    #[test]
    fn lists_the_observed_panes_for_its_world() {
        let world = ShellWorld::test("ars.dev", 1);
        let lines = pane_lines(
            &world,
            &[observation(&world, "%1"), observation(&world, "%2")],
        );

        insta::assert_snapshot!(
            lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            @r###"
        Pane · window “shell”
        Pane · window “make”
        "###
        );
    }

    #[test]
    fn formats_empty_pane_lines() {
        let world = ShellWorld::test("ars.dev", 1);

        insta::assert_snapshot!(
            pane_lines(&world, &[])
                .into_iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            @"No observed Byobu panes"
        );
    }

    #[test]
    fn bounds_long_pane_lists_with_an_overflow_row() {
        let world = ShellWorld::test("ars.dev", 1);
        let panes = (1..=8)
            .map(|index| observation(&world, &format!("%{index}")))
            .collect::<Vec<_>>();

        insta::assert_snapshot!(
            bounded_pane_lines(&pane_lines(&world, &panes), MAX_PANE_ROWS)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            @r###"
        Pane · window “shell”
        Pane · window “make”
        Pane · window “window-3”
        Pane · window “window-4”
        Pane · window “window-5”
        +3 more panes
        "###
        );
    }
}
