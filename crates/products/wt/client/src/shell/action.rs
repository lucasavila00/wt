use super::action_queue::{ActionId, Intent, ShellActionQueue};
use super::model::ShellModel;
use super::session::{apply_generation, SessionSet};
use super::{delete, pane, session_viewport, ControlFlows, ShellRuntime};
use anyhow::Result;
use ratatui::layout::Rect;

pub(super) enum Task {
    Create {
        id: ActionId,
        flow: Box<crate::create::Flow>,
    },
    Delete {
        id: ActionId,
        task: Box<delete::Task>,
    },
    Focus {
        id: ActionId,
    },
}

impl Task {
    pub(super) fn blocks_input(&self) -> bool {
        matches!(self, Self::Create { flow, .. } if flow.blocks_input())
    }

    pub(super) fn blocking_create_mut(&mut self) -> Option<(ActionId, &mut crate::create::Flow)> {
        match self {
            Self::Create { id, flow } if flow.blocks_input() => Some((*id, flow)),
            _ => None,
        }
    }

    pub(super) fn render_overlay(&self, frame: &mut ratatui::Frame<'_>) {
        if let Self::Create { flow, .. } = self {
            if flow.blocks_input() {
                flow.render_overlay(frame, frame.area());
            }
        }
    }

    fn id(&self) -> ActionId {
        match self {
            Self::Create { id, .. } | Self::Delete { id, .. } | Self::Focus { id } => *id,
        }
    }
}

pub(super) fn start_next(
    flows: &mut ControlFlows,
    sessions: &mut SessionSet,
    model: &mut ShellModel,
    runtime: &ShellRuntime<'_>,
    area: Rect,
) -> bool {
    if flows.task.is_some() {
        return false;
    }
    let Some(active) = flows.actions.activate_next("Starting").cloned() else {
        return false;
    };
    let id = active.entry.id;
    let started = match active.entry.intent {
        Intent::Create(input) => crate::create::Flow::start(runtime.config, input).map(|flow| {
            model.show_worlds();
            flows.actions.update_phase(id, "Creating world");
            Task::Create {
                id,
                flow: Box::new(flow),
            }
        }),
        Intent::Delete(world) => delete::Task::start(runtime.config, *world).map(|task| {
            flows.actions.update_phase(id, "Deleting world");
            Task::Delete {
                id,
                task: Box::new(task),
            }
        }),
        Intent::OpenPane(target) => {
            let (rows, columns) = session_viewport(model, area);
            if runtime
                .focus
                .start(id, sessions, model, target, rows, columns)
            {
                flows.actions.update_phase(id, "Focusing pane");
                Ok(Task::Focus { id })
            } else {
                Err(anyhow::anyhow!("Pane is no longer openable"))
            }
        }
    };
    match started {
        Ok(task) => flows.task = Some(task),
        Err(error) => {
            flows.actions.acknowledge(id, false);
            flows.action_error = Some(format!("{error:#}"));
        }
    }
    true
}

pub(super) fn poll(
    flows: &mut ControlFlows,
    sessions: &mut SessionSet,
    model: &mut ShellModel,
    runtime: &ShellRuntime<'_>,
    area: Rect,
) -> Result<bool> {
    let Some(mut task) = flows.task.take() else {
        return Ok(false);
    };
    if !flows.actions.is_active(task.id()) {
        return Ok(false);
    }
    let mut keep = true;
    let changed = match &mut task {
        Task::Create { id, flow } => match flow.poll() {
            crate::create::FlowAction::None => false,
            crate::create::FlowAction::Changed => {
                if let Some(status) = flow.status() {
                    flows.actions.update_phase(*id, status);
                }
                true
            }
            crate::create::FlowAction::Created(created) => {
                runtime.refresh.invalidate();
                let mut candidate = model.context_worlds();
                candidate
                    .push(pane::ShellWorld::from_world(&created.context, &created.world).source);
                let (rows, columns) = session_viewport(model, area);
                match apply_generation(
                    runtime.config,
                    sessions,
                    model,
                    candidate,
                    model.control().capacity(),
                    model.control().capacities().clone(),
                    rows,
                    columns,
                ) {
                    Ok(()) => {
                        flows.actions.acknowledge(*id, true);
                        keep = false;
                    }
                    Err(error) => {
                        fail(flows, *id, error, &mut keep);
                    }
                }
                true
            }
            crate::create::FlowAction::Failed(error) => {
                flows.actions.acknowledge(*id, false);
                flows.action_error = Some(error);
                keep = false;
                true
            }
            crate::create::FlowAction::Cancel => {
                flows.actions.acknowledge(*id, false);
                keep = false;
                true
            }
            crate::create::FlowAction::Cancelling => true,
            crate::create::FlowAction::Submit(_) => {
                unreachable!("active creation submitted")
            }
        },
        Task::Delete { id, task } => match task.poll() {
            None => false,
            Some(Ok(identity)) => {
                runtime.refresh.invalidate();
                let candidate = model
                    .context_worlds()
                    .into_iter()
                    .filter(|world| {
                        world.context != identity.context
                            || world.world.world_id != identity.world_id
                    })
                    .collect();
                let (rows, columns) = session_viewport(model, area);
                match apply_generation(
                    runtime.config,
                    sessions,
                    model,
                    candidate,
                    model.control().capacity(),
                    model.control().capacities().clone(),
                    rows,
                    columns,
                ) {
                    Ok(()) => {
                        flows.actions.acknowledge(*id, true);
                        keep = false;
                    }
                    Err(error) => {
                        fail(flows, *id, error, &mut keep);
                    }
                }
                true
            }
            Some(Err(error)) => fail(flows, *id, error, &mut keep),
        },
        Task::Focus { .. } => false,
    };
    if keep {
        flows.task = Some(task);
    }
    Ok(changed)
}

fn fail(flows: &mut ControlFlows, id: ActionId, error: String, keep: &mut bool) -> bool {
    flows.actions.acknowledge(id, false);
    flows.action_error = Some(error);
    *keep = false;
    true
}

pub(super) fn apply_removed(actions: &mut ShellActionQueue, _model: &mut ShellModel) -> bool {
    let removed = actions.take_removed();
    !removed.is_empty()
}
