use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent};
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use std::collections::BTreeSet;
use wt_client::config::ClientConfig;
use wt_control_protocol::{Capacity, CapacityResource, World, WorldName};

mod form;
pub(crate) mod headless;
mod task;

pub(crate) use form::{Action as FormAction, Form, Input};
use task::{Task, TaskEvent};

#[derive(Clone, Debug)]
pub(crate) struct Created {
    pub(crate) context: String,
    pub(crate) world: World,
}

#[derive(Clone, Debug)]
pub(crate) enum FlowAction {
    None,
    Changed,
    Submit(Input),
    Cancel,
    Cancelling,
    Created(Box<Created>),
    Failed(String),
}

#[derive(Debug)]
enum Phase {
    Form,
    Creating {
        world: String,
        resources: String,
        status: String,
    },
    Capacity(String),
}

pub(crate) struct Flow {
    form: Option<Form>,
    phase: Phase,
    task: Option<Task>,
    world: Option<String>,
    resources: Option<String>,
    progress: crate::progress_toast::ProgressToast,
}

impl Flow {
    fn new(form: Form) -> Self {
        Self {
            form: Some(form),
            phase: Phase::Form,
            task: None,
            world: None,
            resources: None,
            progress: crate::progress_toast::ProgressToast::new(),
        }
    }

    pub(crate) fn start(config: &ClientConfig, input: Input) -> Result<Self> {
        let world = format!("{}.{}", input.context, input.name);
        let memory = if input.memory_mib.is_multiple_of(1024) {
            format!("{}G", input.memory_mib / 1024)
        } else {
            format!("{}MiB", input.memory_mib)
        };
        let resources = format!("{} CPU · {memory} · {}G disk", input.vcpus, input.disk_gib);
        let task = Task::start(config, input)?;
        Ok(Self {
            form: None,
            phase: Phase::Creating {
                world: world.clone(),
                resources: resources.clone(),
                status: "WT is provisioning the guest".into(),
            },
            task: Some(task),
            world: Some(world),
            resources: Some(resources),
            progress: crate::progress_toast::ProgressToast::new(),
        })
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _config: &ClientConfig) -> FlowAction {
        match &self.phase {
            Phase::Form => match self
                .form
                .as_mut()
                .expect("form phase has a form")
                .handle_key(key)
            {
                FormAction::None => FlowAction::None,
                FormAction::Cancel => FlowAction::Cancel,
                FormAction::Submit(input) => FlowAction::Submit(input),
            },
            Phase::Creating { .. } => FlowAction::None,
            Phase::Capacity(_) => match key.code {
                KeyCode::Enter => {
                    if let Some(task) = &self.task {
                        task.retry(true);
                    }
                    self.phase = Phase::Creating {
                        world: self.world.clone().unwrap_or_else(|| "world".into()),
                        resources: self.resources.clone().unwrap_or_default(),
                        status: "WT is retrying world creation".into(),
                    };
                    self.progress.reset();
                    FlowAction::None
                }
                KeyCode::Esc => {
                    if let Some(task) = &self.task {
                        task.retry(false);
                    }
                    self.phase = Phase::Creating {
                        world: self.world.clone().unwrap_or_else(|| "world".into()),
                        resources: self.resources.clone().unwrap_or_default(),
                        status: "Cancelling world creation".into(),
                    };
                    FlowAction::Cancelling
                }
                _ => FlowAction::None,
            },
        }
    }

    pub(crate) fn handle_paste(&mut self, text: &str) -> FlowAction {
        if matches!(self.phase, Phase::Form) {
            let _ = self
                .form
                .as_mut()
                .expect("form phase has a form")
                .handle_paste(text);
        }
        FlowAction::None
    }

    pub(crate) fn handle_mouse(&mut self, mouse: event::MouseEvent, area: Rect) -> FlowAction {
        if !matches!(self.phase, Phase::Form) {
            return FlowAction::None;
        }
        match self
            .form
            .as_mut()
            .expect("form phase has a form")
            .handle_mouse(mouse, area)
        {
            FormAction::None => FlowAction::None,
            FormAction::Cancel => FlowAction::Cancel,
            FormAction::Submit(_) => unreachable!("the fields stage only advances to review"),
        }
    }

    pub(crate) fn poll(&mut self) -> FlowAction {
        let Some(event) = self.task.as_ref().and_then(Task::poll) else {
            return FlowAction::None;
        };
        match event {
            TaskEvent::Progress(status) => {
                if let Phase::Creating {
                    status: current, ..
                } = &mut self.phase
                {
                    *current = status;
                }
                FlowAction::Changed
            }
            TaskEvent::Capacity(message) => {
                self.phase = Phase::Capacity(message);
                FlowAction::Changed
            }
            TaskEvent::Finished(Ok(created)) => FlowAction::Created(created),
            TaskEvent::Finished(Err(error)) => {
                self.task = None;
                FlowAction::Failed(error)
            }
        }
    }

    pub(crate) fn render(&self, frame: &mut ratatui::Frame<'_>, area: Rect) {
        if let Some(form) = &self.form {
            form.render(frame, area);
        }
        self.render_status(frame, area);
    }

    pub(crate) fn render_overlay(&self, frame: &mut ratatui::Frame<'_>, area: Rect) {
        if let Some(form) = &self.form {
            form.render_overlay(frame, area);
        }
        self.render_status(frame, area);
    }

    fn render_status(&self, frame: &mut ratatui::Frame<'_>, area: Rect) {
        let (title, message, help) = match &self.phase {
            Phase::Form => return,
            Phase::Creating { .. } => {
                self.render_progress(frame, area);
                return;
            }
            Phase::Capacity(message) => (
                "World capacity is full",
                message.as_str(),
                "Enter retry · Esc cancel",
            ),
        };
        render_status(frame, area, title, message, help);
    }

    pub(crate) fn blocks_input(&self) -> bool {
        !matches!(self.phase, Phase::Creating { .. })
    }

    pub(crate) fn creating_world(&self) -> Option<(&str, &str)> {
        match &self.phase {
            Phase::Creating {
                world, resources, ..
            } => Some((world, resources)),
            _ => None,
        }
    }

    pub(crate) fn status(&self) -> Option<&str> {
        match &self.phase {
            Phase::Creating { status, .. } => Some(status),
            Phase::Capacity(_) => Some("Waiting for capacity"),
            Phase::Form => None,
        }
    }

    pub(crate) fn render_progress(&self, frame: &mut ratatui::Frame<'_>, outer: Rect) {
        let Phase::Creating { world, status, .. } = &self.phase else {
            return;
        };
        self.progress
            .render(frame, outer, "World creation", world, status);
    }

    pub(crate) fn handle_progress_mouse(&mut self, event: &Event, outer: Rect) -> bool {
        if !matches!(self.phase, Phase::Creating { .. }) {
            return false;
        }
        self.progress.handle_mouse(event, outer)
    }
}

pub(crate) fn prepare_with_author(
    config: &ClientConfig,
    author: crate::git_author::GitAuthor,
    used_names: &BTreeSet<String>,
    capacities: std::collections::BTreeMap<String, wt_control_protocol::ResourceCapacity>,
) -> Result<Flow> {
    Form::new(config, author, used_names, capacities).map(Flow::new)
}

fn render_status(
    frame: &mut ratatui::Frame<'_>,
    outer: Rect,
    title: &str,
    message: &str,
    help: &str,
) {
    let width = 64.min(outer.width);
    let height = 10.min(outer.height);
    let area = Rect::new(
        outer.x + outer.width.saturating_sub(width) / 2,
        outer.y + outer.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, area);
    frame.render_widget(Block::new().borders(Borders::ALL).title(title), area);
    let inner = area.inner(Margin::new(2, 1));
    let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
    frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: false }), rows[0]);
    frame.render_widget(
        Paragraph::new(help)
            .alignment(Alignment::Center)
            .style(Style::new().fg(Color::DarkGray)),
        rows[1],
    );
}

pub(crate) fn capacity_message(context: &str, name: &WorldName, capacity: &Capacity) -> String {
    let (resource, unit) = match capacity.resource {
        CapacityResource::Cpu => ("CPU", "CPU"),
        CapacityResource::Memory => ("memory", "MiB"),
        CapacityResource::Disk => ("disk", "GiB"),
    };
    format!(
        "{context} has {} {unit} of {} {unit} world {resource} reserved; {name} requests {} {unit}.\nFree capacity with `wt ls` and `wt stop CONTEXT.WORLD` or `wt rm CONTEXT.WORLD`.",
        capacity.reserved, capacity.total, capacity.requested
    )
}
